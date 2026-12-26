package config

import (
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/opus-casino/casino/internal/provider/amatic"
	"github.com/opus-casino/casino/internal/provider/amusnet"
	"github.com/opus-casino/casino/internal/provider/pgsoft"
	"github.com/opus-casino/casino/internal/provider/pragmatic"
)

// Config holds all casino service configuration.
type Config struct {
	// Server
	GRPCPort int
	HTTPPort string

	// Database
	DatabaseURL string

	// Redis / DragonflyDB
	RedisAddr     string
	RedisPassword string
	RedisDB       int

	// gRPC upstreams
	WalletGRPCAddr string
	UserGRPCAddr   string

	// JWT Ed25519 public key (base64-encoded DER)
	JWTPublicKey string

	// Default currency (ISO 4217) for wallet reads/writes and for the currency
	// handed to the slot providers. Providers require one explicit code per
	// session; it used to be the literal "USD" while wallets are multi-currency.
	DefaultCurrency string

	// Environment
	Env string

	// Slot Providers
	Pragmatic pragmatic.Config
	PGSoft    pgsoft.Config
	Amatic    amatic.Config
	Amusnet   amusnet.Config
}

// redisAddr resolves the Redis/Dragonfly endpoint.
//
// Every other Go service reads REDIS_ADDR; casino composed REDIS_HOST+":"+PORT
// itself, so one deployment contract behaved differently from the rest and an
// operator setting only REDIS_ADDR silently got localhost. REDIS_ADDR now wins,
// with the host/port pair kept as the fallback.
func redisAddr() string {
	if addr := strings.TrimSpace(getEnv("REDIS_ADDR", "")); addr != "" {
		return addr
	}
	return getEnv("REDIS_HOST", "localhost") + ":" + getEnv("REDIS_PORT", "6379")
}

// Load reads configuration from environment variables.
func Load() *Config {
	grpcPort, _ := strconv.Atoi(getEnv("GRPC_PORT", "50057"))
	replayWindow, _ := strconv.Atoi(getEnv("PRAGMATIC_REPLAY_WINDOW_SEC", "180"))

	return &Config{
		GRPCPort: grpcPort,
		HTTPPort: getEnv("PORT", "8086"),

		DatabaseURL:     getEnv("DATABASE_URL", "postgres://postgres:postgres@localhost:5432/opus_casino?sslmode=disable"),
		RedisAddr:       redisAddr(),
		RedisPassword:   getEnv("REDIS_PASSWORD", ""),
		RedisDB:         getIntEnv("REDIS_DB", 0),
		WalletGRPCAddr:  getEnv("WALLET_GRPC_ADDR", "localhost:50053"),
		UserGRPCAddr:    getEnv("USER_GRPC_ADDR", "localhost:50052"),
		JWTPublicKey:    getEnv("JWT_ED25519_PUBLIC_KEY", ""),
		DefaultCurrency: defaultCurrency(),
		Env:             getEnv("APP_ENV", "development"),

		Pragmatic: pragmatic.Config{
			Enabled:         getBoolEnv("PRAGMATIC_ENABLED", false),
			AgentID:         getEnv("PRAGMATIC_AGENT_ID", ""),
			SecretKey:       getEnv("PRAGMATIC_SECRET_KEY", ""),
			APIURL:          getEnv("PRAGMATIC_API_URL", "https://api.prerelease-env.biz"),
			HTTPTimeout:     10 * time.Second,
			ReplayWindowSec: replayWindow,
		},

		PGSoft: pgsoft.Config{
			Enabled:         getBoolEnv("PGSOFT_ENABLED", false),
			OperatorToken:   getEnv("PGSOFT_OPERATOR_TOKEN", ""),
			SecretKey:       getEnv("PGSOFT_SECRET_KEY", ""),
			APIURL:          getEnv("PGSOFT_API_URL", "https://api.pgsoft-games.com"),
			HTTPTimeout:     10 * time.Second,
			ReplayWindowSec: getIntEnv("PGSOFT_REPLAY_WINDOW_SEC", replayWindow),
		},

		Amatic: amatic.Config{
			Enabled:         getBoolEnv("AMATIC_ENABLED", false),
			OperatorID:      getEnv("AMATIC_OPERATOR_ID", ""),
			APIPassword:     getEnv("AMATIC_API_PASSWORD", ""),
			SecretKey:       getEnv("AMATIC_SECRET_KEY", ""),
			APIURL:          getEnv("AMATIC_API_URL", "https://api.amatic-industries.com"),
			HTTPTimeout:     10 * time.Second,
			ReplayWindowSec: getIntEnv("AMATIC_REPLAY_WINDOW_SEC", replayWindow),
		},

		Amusnet: amusnet.Config{
			Enabled:         getBoolEnv("AMUSNET_ENABLED", false),
			OperatorID:      getEnv("AMUSNET_OPERATOR_ID", ""),
			SecretKey:       getEnv("AMUSNET_SECRET_KEY", ""),
			APIURL:          getEnv("AMUSNET_API_URL", "https://api.amusnet.com"),
			ClientCertPath:  getEnv("AMUSNET_CLIENT_CERT_PATH", ""),
			ClientKeyPath:   getEnv("AMUSNET_CLIENT_KEY_PATH", ""),
			HTTPTimeout:     15 * time.Second,
			ReplayWindowSec: getIntEnv("AMUSNET_REPLAY_WINDOW_SEC", replayWindow),
		},
	}
}

// defaultCurrency normalises DEFAULT_CURRENCY.
//
// An empty variable (or one with only spaces) is a common compose mistake and
// would otherwise be passed to the wallet and the slot providers as "", which
// they reject. The service performs the same normalisation, but failing here
// keeps `Load()` self-consistent.
func defaultCurrency() string {
	code := strings.ToUpper(strings.TrimSpace(getEnv("DEFAULT_CURRENCY", "USD")))
	if code == "" {
		return "USD"
	}
	return code
}

func getEnv(key, defaultValue string) string {
	if value, exists := os.LookupEnv(key); exists {
		return value
	}
	return defaultValue
}

func getIntEnv(key string, defaultValue int) int {
	if value, exists := os.LookupEnv(key); exists {
		if intValue, err := strconv.Atoi(value); err == nil {
			return intValue
		}
	}
	return defaultValue
}

func getBoolEnv(key string, defaultValue bool) bool {
	if value, exists := os.LookupEnv(key); exists {
		return value == "true" || value == "1" || value == "yes"
	}
	return defaultValue
}
