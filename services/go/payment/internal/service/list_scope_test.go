package service

import (
	"context"
	"testing"

	"github.com/opus-casino/payment/internal/domain"
	"github.com/opus-casino/payment/internal/repository"
)

// The back office (admin-bff) lists deposits and withdrawals with an empty user
// id because payment.v1 has no wildcard field. The repository always filtered on
// `user_id = ?`, so the finance pages received an empty page for user 0 instead
// of every deposit. An empty id must now mean "all users".
func TestListPaymentsWithZeroUserIDQueriesAllUsers(t *testing.T) {
	userScoped, allScoped := false, false
	repo := &MockPaymentRepository{
		ListByUserIDFunc: func(_ context.Context, _ int64, _ repository.ListFilter) (*repository.ListResult[domain.Payment], error) {
			userScoped = true
			return &repository.ListResult[domain.Payment]{}, nil
		},
		ListAllFunc: func(_ context.Context, _ repository.ListFilter) (*repository.ListResult[domain.Payment], error) {
			allScoped = true
			return &repository.ListResult[domain.Payment]{Items: []domain.Payment{{ID: 1}}}, nil
		},
	}
	svc := NewPaymentService(repo, nil, nil, nil, nil, nil, nil, nil, noopTracer(), "")

	result, err := svc.ListPayments(context.Background(), ListPaymentsRequest{UserID: 0, Limit: 10})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if userScoped || !allScoped {
		t.Fatalf("user_id=0 must list all users (userScoped=%v allScoped=%v)", userScoped, allScoped)
	}
	if len(result.Items) != 1 {
		t.Fatalf("expected the platform-wide page, got %d items", len(result.Items))
	}
}

func TestListPaymentsWithUserIDStaysUserScoped(t *testing.T) {
	userScoped, allScoped := false, false
	repo := &MockPaymentRepository{
		ListByUserIDFunc: func(_ context.Context, userID int64, _ repository.ListFilter) (*repository.ListResult[domain.Payment], error) {
			userScoped = userID == 42
			return &repository.ListResult[domain.Payment]{}, nil
		},
		ListAllFunc: func(_ context.Context, _ repository.ListFilter) (*repository.ListResult[domain.Payment], error) {
			allScoped = true
			return &repository.ListResult[domain.Payment]{}, nil
		},
	}
	svc := NewPaymentService(repo, nil, nil, nil, nil, nil, nil, nil, noopTracer(), "")

	if _, err := svc.ListPayments(context.Background(), ListPaymentsRequest{UserID: 42}); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if !userScoped || allScoped {
		t.Fatalf("a real user id must stay user-scoped (userScoped=%v allScoped=%v)", userScoped, allScoped)
	}
}

func TestListWithdrawalsWithZeroUserIDQueriesAllUsers(t *testing.T) {
	userScoped, allScoped := false, false
	repo := &MockWithdrawalRepository{
		ListByUserIDFunc: func(_ context.Context, _ int64, _ repository.ListFilter) (*repository.ListResult[domain.Withdrawal], error) {
			userScoped = true
			return &repository.ListResult[domain.Withdrawal]{}, nil
		},
		ListAllFunc: func(_ context.Context, _ repository.ListFilter) (*repository.ListResult[domain.Withdrawal], error) {
			allScoped = true
			return &repository.ListResult[domain.Withdrawal]{}, nil
		},
	}
	svc := NewWithdrawalService(repo, nil, nil, nil, nil, nil, nil, nil, noopTracer(), "")

	if _, err := svc.ListWithdrawals(context.Background(), ListPaymentsRequest{UserID: 0}); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if userScoped || !allScoped {
		t.Fatalf("user_id=0 must list all withdrawals (userScoped=%v allScoped=%v)", userScoped, allScoped)
	}
}
