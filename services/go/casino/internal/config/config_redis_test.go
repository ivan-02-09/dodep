package config

import "testing"

// casino is the only Go service that used to compose REDIS_HOST + ":" +
// REDIS_PORT itself, so a deployment that set only REDIS_ADDR (the contract
// every other service follows) silently connected to localhost.
func TestRedisAddr(t *testing.T) {
	t.Setenv("REDIS_ADDR", "dragonfly:6379")
	t.Setenv("REDIS_HOST", "ignored-host")
	t.Setenv("REDIS_PORT", "1111")
	if got := Load().RedisAddr; got != "dragonfly:6379" {
		t.Fatalf("REDIS_ADDR must win, got %q", got)
	}

	t.Setenv("REDIS_ADDR", "   ")
	if got := Load().RedisAddr; got != "ignored-host:1111" {
		t.Fatalf("a blank REDIS_ADDR must fall back to host/port, got %q", got)
	}

	t.Setenv("REDIS_ADDR", "")
	t.Setenv("REDIS_HOST", "")
	t.Setenv("REDIS_PORT", "")
	if got := Load().RedisAddr; got != "localhost:6379" {
		t.Fatalf("expected the local development default, got %q", got)
	}
}
