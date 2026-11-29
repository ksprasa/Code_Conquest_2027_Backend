# Code Conquest backend

Rust server (axum + sqlx/SQLite). Right now it handles **accounts only**: signup, email verification by one-time code, login, and JWT sessions. Everything else the frontend ([Code_Conquest_2027_Frontend](https://github.com/ksprasa/Code_Conquest_2027_Frontend)) shows is still mock data.

## Run

Requires a Rust toolchain.

```bash
cp .env.example .env   # fill in JWT_SECRET and SMTP credentials
cargo run              # http://127.0.0.1:4000, API under /api
cargo test
```

The SQLite file (`DATABASE_URL`, default `app.db`) is created on first run and migrations in `migrations/` apply automatically.

## Routes

| Method | Path | Body | Returns |
|---|---|---|---|
| GET | `/health` | – | `{ ok: true }` |
| POST | `/api/auth/signup` | `{ username, email, password, displayName }` | 201 `{ ok, message }`; emails a code |
| POST | `/api/auth/otp/send` | `{ email }` | `{ ok, message }` (same reply whether or not the email exists) |
| POST | `/api/auth/otp/verify` | `{ email, code }` | `{ user, token, expiresIn }` |
| POST | `/api/auth/login` | `{ email, password }` (`email` may be the username) | `{ user, token, expiresIn }`; 403 if not verified |
| POST | `/api/auth/logout` | – | 204 (tokens are stateless; the client discards it) |
| GET | `/api/auth/me` | `Authorization: Bearer <token>` | `user` |

`user` is `{ id, username, email, displayName, createdAt }`. Errors are `{ ok: false, error: "<message>" }`.

## Rules worth knowing

- Usernames: 3-20 letters, digits or `_`. Passwords: 8+ characters, hashed with argon2.
- Codes: 6 digits, valid for `OTP_EXPIRY` seconds, 5 tries per code (checked atomically, so parallel guesses can't get extra tries). Requesting a new code replaces the old one, but at most one code per email per 60 seconds (`OTP_RESEND_COOLDOWN_SECS` in `db.rs`); requests inside the cooldown are silently ignored.
- Codes are only sent to unverified accounts. A valid code signs you in, so sending them to verified accounts would turn them into a password bypass.
- SQLite runs in WAL mode with a 10 s busy timeout, so concurrent requests queue rather than failing with "database is locked".
- Mail is sent in the background. A failed send doesn't fail the request; it's printed as `failed to send otp mail to ...` in the server output.
- Mail goes out from `MAIL_FROM` with display name `MAIL_FROM_NAME`. With Gmail, `MAIL_FROM` must match `SMTP_USERNAME` and `SMTP_PASSWORD` must be an app password.

## Layout

| File | What it does |
|---|---|
| `src/main.rs` | Loads `.env`, connects the DB, starts the server |
| `src/server.rs` | Route table, CORS (`CLIENT_ORIGIN`), graceful shutdown |
| `src/handlers.rs` | Request handlers |
| `src/models.rs` | DB row + JSON request/response types |
| `src/db.rs` | SQL queries, OTP check |
| `src/auth.rs` | Password hashing, code generation, JWT |
| `src/mail/` | SMTP sender and `{{placeholder}}` template rendering |
| `src/config.rs` | Reads environment variables |
| `templates/` | OTP email (HTML + plain text) |
| `migrations/` | SQL schema |

All environment variables are listed in `.env.example`.

## Running with the frontend

The frontend's Vite dev server proxies `/api/*` to `localhost:4000`, so keep `SERVER_PORT=4000` in dev and no CORS setup is needed. In production, set `CLIENT_ORIGIN` to the frontend's origin to restrict CORS.
