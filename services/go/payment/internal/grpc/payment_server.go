package grpc

import (
	"context"
	"errors"
	"strconv"
	"strings"

	"go.uber.org/zap"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/timestamppb"

	commonv1 "github.com/opus-casino/proto/gen/go/common/v1"
	paymentv1 "github.com/opus-casino/proto/gen/go/payment/v1"

	"github.com/opus-casino/payment/internal/domain"
	"github.com/opus-casino/payment/internal/service"
)

// PaymentServer implements payment.v1.PaymentService.
//
// The proto service was never registered before this file existed: the gateway
// only served gRPC health, so every call from admin-bff (finance pages, deposit
// and withdrawal lookups) failed with Unimplemented even though the HTTP API
// worked.
//
// Only the read paths admin-bff actually calls are implemented. Mutating RPCs
// (CreateDeposit, RequestWithdrawal, ...) deliberately return Unimplemented
// rather than being silently half-wired: they move money and need the
// idempotency and lock handling the HTTP handlers already perform.
type PaymentServer struct {
	paymentv1.UnimplementedPaymentServiceServer

	payments    *service.PaymentService
	withdrawals *service.WithdrawalService
	log         *zap.Logger
}

// NewPaymentServer wires the gRPC surface to the existing service layer.
func NewPaymentServer(
	payments *service.PaymentService,
	withdrawals *service.WithdrawalService,
	log *zap.Logger,
) *PaymentServer {
	return &PaymentServer{
		payments:    payments,
		withdrawals: withdrawals,
		log:         log,
	}
}

// ListDeposits returns deposit history.
//
// admin-bff calls this with an empty user id to list deposits for the whole
// platform (finance dashboard); the proto has no such wildcard, so an empty
// value is treated as "all users" and the repository is queried through a
// zero-value filter.
func (s *PaymentServer) ListDeposits(ctx context.Context, req *paymentv1.ListDepositsRequest) (*paymentv1.ListDepositsResponse, error) {
	userID, err := parseUserID(req.GetUserId())
	if err != nil {
		return nil, err
	}

	pageSize := int32(20)
	cursor := ""
	if req.GetPagination() != nil {
		if req.GetPagination().GetPageSize() > 0 {
			pageSize = req.GetPagination().GetPageSize()
		}
		cursor = req.GetPagination().GetCursor()
	}

	result, err := s.payments.ListPayments(ctx, service.ListPaymentsRequest{
		UserID: userID,
		Limit:  int(pageSize),
		Cursor: cursor,
		Status: statusFilter(req.GetStatus()),
	})
	if err != nil {
		return nil, toStatus(ctx, s.log, "ListDeposits", err)
	}

	deposits := make([]*paymentv1.Deposit, 0, len(result.Items))
	for i := range result.Items {
		deposits = append(deposits, paymentToProto(&result.Items[i]))
	}

	return &paymentv1.ListDepositsResponse{
		Deposits: deposits,
		Pagination: &commonv1.PageResponse{
			NextCursor: result.NextCursor,
			HasMore:    result.HasMore,
		},
	}, nil
}

// GetDeposit returns a single deposit by its UUID.
func (s *PaymentServer) GetDeposit(ctx context.Context, req *paymentv1.GetDepositRequest) (*paymentv1.GetDepositResponse, error) {
	id := strings.TrimSpace(req.GetDepositId())
	if id == "" {
		return nil, status.Error(codes.InvalidArgument, "deposit_id is required")
	}

	payment, err := s.payments.GetPayment(ctx, id)
	if err != nil {
		return nil, toStatus(ctx, s.log, "GetDeposit", err)
	}
	if payment == nil {
		return nil, status.Errorf(codes.NotFound, "deposit %s not found", id)
	}

	return &paymentv1.GetDepositResponse{Deposit: paymentToProto(payment)}, nil
}

// ListWithdrawals returns withdrawal history.
func (s *PaymentServer) ListWithdrawals(ctx context.Context, req *paymentv1.ListWithdrawalsRequest) (*paymentv1.ListWithdrawalsResponse, error) {
	userID, err := parseUserID(req.GetUserId())
	if err != nil {
		return nil, err
	}

	pageSize := int32(20)
	cursor := ""
	if req.GetPagination() != nil {
		if req.GetPagination().GetPageSize() > 0 {
			pageSize = req.GetPagination().GetPageSize()
		}
		cursor = req.GetPagination().GetCursor()
	}

	result, err := s.withdrawals.ListWithdrawals(ctx, service.ListPaymentsRequest{
		UserID: userID,
		Limit:  int(pageSize),
		Cursor: cursor,
		Status: statusFilter(req.GetStatus()),
	})
	if err != nil {
		return nil, toStatus(ctx, s.log, "ListWithdrawals", err)
	}

	withdrawals := make([]*paymentv1.Withdrawal, 0, len(result.Items))
	for i := range result.Items {
		withdrawals = append(withdrawals, withdrawalToProto(&result.Items[i]))
	}

	return &paymentv1.ListWithdrawalsResponse{
		Withdrawals: withdrawals,
		Pagination: &commonv1.PageResponse{
			NextCursor: result.NextCursor,
			HasMore:    result.HasMore,
		},
	}, nil
}

// GetWithdrawal returns a single withdrawal by its UUID.
func (s *PaymentServer) GetWithdrawal(ctx context.Context, req *paymentv1.GetWithdrawalRequest) (*paymentv1.GetWithdrawalResponse, error) {
	id := strings.TrimSpace(req.GetWithdrawalId())
	if id == "" {
		return nil, status.Error(codes.InvalidArgument, "withdrawal_id is required")
	}

	withdrawal, err := s.withdrawals.GetWithdrawal(ctx, id)
	if err != nil {
		return nil, toStatus(ctx, s.log, "GetWithdrawal", err)
	}
	if withdrawal == nil {
		return nil, status.Errorf(codes.NotFound, "withdrawal %s not found", id)
	}

	return &paymentv1.GetWithdrawalResponse{Withdrawal: withdrawalToProto(withdrawal)}, nil
}

// parseUserID converts the proto UserId wrapper into the int64 the service
// layer uses. An empty wrapper means "not filtered by user".
func parseUserID(user *commonv1.UserId) (int64, error) {
	if user == nil {
		return 0, nil
	}
	raw := strings.TrimSpace(user.GetValue())
	if raw == "" {
		return 0, nil
	}
	id, err := strconv.ParseInt(raw, 10, 64)
	if err != nil {
		return 0, status.Errorf(codes.InvalidArgument, "invalid user_id %q", raw)
	}
	return id, nil
}

// statusFilter maps the proto enum onto the lowercase status string the
// repository expects. UNSPECIFIED means "no filter".
func statusFilter(s commonv1.TransactionStatus) string {
	switch s {
	case commonv1.TransactionStatus_TRANSACTION_STATUS_PENDING:
		return string(domain.PaymentStatusPending)
	case commonv1.TransactionStatus_TRANSACTION_STATUS_PROCESSING:
		return string(domain.PaymentStatusConfirming)
	case commonv1.TransactionStatus_TRANSACTION_STATUS_COMPLETED:
		return string(domain.PaymentStatusFinished)
	case commonv1.TransactionStatus_TRANSACTION_STATUS_FAILED:
		return string(domain.PaymentStatusFailed)
	case commonv1.TransactionStatus_TRANSACTION_STATUS_CANCELLED:
		return string(domain.PaymentStatusRefunded)
	default:
		return ""
	}
}

// toStatus converts a repository/service error into a gRPC status without
// leaking SQL text to the caller.
func toStatus(ctx context.Context, log *zap.Logger, method string, err error) error {
	if errors.Is(err, context.Canceled) || ctx.Err() != nil {
		return status.Error(codes.Canceled, "request cancelled")
	}
	log.Error(method+" failed", zap.Error(err))
	return status.Error(codes.Internal, "payment service error")
}

func paymentToProto(p *domain.Payment) *paymentv1.Deposit {
	deposit := &paymentv1.Deposit{
		Id:          p.UUID.String(),
		UserId:      &commonv1.UserId{Value: strconv.FormatInt(p.UserID, 10)},
		Amount:      &commonv1.Money{Amount: p.RequestedAmount.String(), Currency: p.FiatCurrency},
		Currency:    p.CryptoCurrency,
		Status:      paymentStatusToProto(p.Status),
		CreatedAt:   timestamppb.New(p.CreatedAt),
		UpdatedAt:   timestamppb.New(p.UpdatedAt),
		ProviderTransactionId: p.PaymentID,
	}
	if p.ActualAmount != nil {
		deposit.NetAmount = &commonv1.Money{Amount: p.ActualAmount.String(), Currency: p.FiatCurrency}
	}
	if p.CompletedAt != nil {
		deposit.CompletedAt = timestamppb.New(*p.CompletedAt)
	}
	if p.IdempotencyKey != "" {
		deposit.IdempotencyKey = p.IdempotencyKey
	}
	return deposit
}

func withdrawalToProto(w *domain.Withdrawal) *paymentv1.Withdrawal {
	withdrawal := &paymentv1.Withdrawal{
		Id:                    w.UUID.String(),
		UserId:                &commonv1.UserId{Value: strconv.FormatInt(w.UserID, 10)},
		Amount:                &commonv1.Money{Amount: w.Amount.String(), Currency: w.FiatCurrency},
		Currency:              w.CryptoCurrency,
		Status:                withdrawalStatusToProto(w.Status),
		ProviderTransactionId: w.WithdrawalID,
		CreatedAt:             timestamppb.New(w.CreatedAt),
		UpdatedAt:             timestamppb.New(w.UpdatedAt),
	}
	if w.CompletedAt != nil {
		withdrawal.CompletedAt = timestamppb.New(*w.CompletedAt)
	}
	if w.IdempotencyKey != "" {
		withdrawal.IdempotencyKey = w.IdempotencyKey
	}
	return withdrawal
}

func paymentStatusToProto(s domain.PaymentStatus) commonv1.TransactionStatus {
	switch s {
	case domain.PaymentStatusPending, domain.PaymentStatusWaiting:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_PENDING
	case domain.PaymentStatusConfirming, domain.PaymentStatusSending,
		domain.PaymentStatusPartiallyPaid, domain.PaymentStatusConfirmed:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_PROCESSING
	case domain.PaymentStatusFinished:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_COMPLETED
	case domain.PaymentStatusFailed, domain.PaymentStatusExpired:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_FAILED
	case domain.PaymentStatusRefunded:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_CANCELLED
	default:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_UNSPECIFIED
	}
}

func withdrawalStatusToProto(s domain.WithdrawalStatus) commonv1.TransactionStatus {
	switch s {
	case domain.WithdrawalStatusProcessing, domain.WithdrawalStatusSending:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_PROCESSING
	case domain.WithdrawalStatusSent, domain.WithdrawalStatusFinished:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_COMPLETED
	case domain.WithdrawalStatusFailed:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_FAILED
	case domain.WithdrawalStatusCancelled:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_CANCELLED
	default:
		return commonv1.TransactionStatus_TRANSACTION_STATUS_UNSPECIFIED
	}
}
