# Code Conquest backend

Rust server (axum + sqlx/SQLite). Right now it handles **accounts and team registration**: signup (which registers the team), email verification by one-time code, login, and JWT sessions. Everything else the frontend ([Code_Conquest_2027_Frontend](https://github.com/ksprasa/Code_Conquest_2027_Frontend)) shows is still mock data.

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
| POST | `/api/auth/signup` | `{ username, email, password, displayName, team: { name, members: [{ name, email }] } }` | 201 `{ ok, message }`; emails a code |
| POST | `/api/auth/join` | `{ username, email, password, displayName? }` | 201 `{ ok, message }`; emails a code. For invited teammates only: 404 if the email isn't an invited teammate, 409 if it already has an account |
| POST | `/api/auth/otp/send` | `{ email }` | `{ ok, message }` (same reply whether or not the email exists) |
| POST | `/api/auth/otp/verify` | `{ email, code }` | `{ user, token, expiresIn }` |
| POST | `/api/auth/login` | `{ email, password }` (`email` may be the username) | `{ user, token, expiresIn }`; 403 if not verified |
| POST | `/api/auth/logout` | – | 204 (tokens are stateless; the client discards it) |
| GET | `/api/auth/me` | `Authorization: Bearer <token>` | `user` |
| GET | `/api/teams/me` | `Authorization: Bearer <token>` | `team` (captain or teammate); 404 if the account has no team |
| POST | `/api/teams/me/members` | `{ name, email }` + bearer | 201 `team`; adds the teammate and emails an invite. 409 if full, 429 if out of invite emails, 403 for teammates (captain only) |
| DELETE | `/api/teams/me/members/{email}` | bearer | `team`; 409 if it would leave fewer than 2 members, 403 for teammates (captain only) |

`user` is `{ id, username, email, displayName, teamId?, createdAt }`. `team` is `{ id, name, members: [{ name, email, role, invited?, joined? }], elo, rank, wins, losses, createdAt }` (`role` is `captain` or `member`; `invited` says whether a teammate's invite email went out and `joined` whether they've made their own login; `rank` is `null` until matches are played). Errors are `{ ok: false, error: "<message>" }`.

## Rules worth knowing

- Usernames: 3-20 letters, digits or `_`. Passwords: 8+ characters, hashed with argon2.
- Teams are 2-3 people. The person signing up is the captain; `team.members` lists everyone, captain included. Teammates can create their own login with `/api/auth/join` (see below); only the captain can add or remove members. Team names are 3-24 letters, digits, spaces, `_` or `-`, unique ignoring case. Every member's email must differ, and an email can be on only one team. The user, team and members are inserted in one transaction, so a rejected signup leaves nothing behind.
- Invites: teammates get an email saying they're on the team, with a link to `CLIENT_ORIGIN/join?email=...` (default `https://code-conquest.shaastra.org`) where they create their own login with that email. Joining needs the invite to have gone out, then the usual OTP verify signs them in. An unverified account for that email is replaced on a new join attempt, so nobody can squat a teammate's address. Teammates listed at signup are emailed only after the captain verifies, so unverified signups can't mail strangers. A team can trigger at most 6 invite emails in total (`MAX_INVITES_PER_TEAM` in `handlers.rs`). Failed sends are printed as `failed to send invite mail to ...`.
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
| `templates/` | OTP and team-invite emails (HTML + plain text) |
| `migrations/` | SQL schema |

All environment variables are listed in `.env.example`.

## Running with the frontend

The frontend's Vite dev server proxies `/api/*` to `localhost:4000`, so keep `SERVER_PORT=4000` in dev and no CORS setup is needed. In production, set `CLIENT_ORIGIN` to the frontend's origin to restrict CORS; it is also the base URL for links in emails. Emails always call the event "Code Conquest", whatever `MAIL_FROM_NAME` is.
