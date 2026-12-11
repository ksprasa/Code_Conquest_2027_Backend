# Deploying & running Code Conquest (DigitalOcean)

No secrets live in this file. Keep real values in the DO dashboard and a password manager.

## Architecture

- **App Platform app `code-conquest`** (region `blr`, domain `code-conquest.shaastra.org`)
  - `api`: this repo, built from the `Dockerfile`, port 8080, health check `/health`, routed at `/api`
  - `web`: the frontend repo (`Code_Conquest_2027_Frontend`), static site, routed at `/`
- **Managed PostgreSQL cluster `cc-db`** (BLR1), attached in the app spec as component `db`
  (`doadmin` / `defaultdb`). The app reads it as `DATABASE_URL=${db.DATABASE_URL}`.
- **Migrations** in `migrations/` run automatically on API startup.
  They must be committed: a deploy without them has no tables.

## Environment variables (api component)

| Variable | Notes |
|---|---|
| `DATABASE_URL` | `${db.DATABASE_URL}` (from the attached cluster) |
| `JWT_SECRET` | secret; changing it logs everyone out |
| `SMTP_HOST/PORT/USERNAME/PASSWORD`, `MAIL_FROM`, `MAIL_FROM_NAME` | ZeptoMail; password is a secret |
| `OTP_EXPIRY`, `SESSION_EXPIRY` | seconds |
| `CLIENT_ORIGIN` | the site origin, for CORS |
| `SUBMISSIONS_OPEN` | `false` = uploads locked (403). `true` = open |
| `REGISTRATIONS_OPEN` | `false` (default) = signup, teammate join and invites are closed (403). `true` = open |
| `ADMIN_TOKEN` | secret, 16+ chars. Enables `/api/admin/*`. Unset = those routes return 404 |

**Never overwrite `JWT_SECRET` / `SMTP_PASSWORD` with placeholders** when editing the spec: DO stores
them as `EV[...]` encrypted values; leave those lines untouched. `app-spec.yaml` in the repo root
of the workspace holds placeholders only: don't paste it over the live spec.

## Deploy

1. `git add -A migrations && git add -A && git status` (check `.env` and `*.db` are not staged)
2. `git commit` and `git push origin main` (deploy-on-push)
3. Watch the `api` Runtime Logs for `listening on ...`
4. Smoke test:
   - `GET /api/leaderboard` returns `[]`
   - sign up a test team and receive the OTP email
   - `POST /api/submissions` is 401 without a login, 403 with one while locked
   - `GET /api/admin/submissions` is 401 without the admin token and `[]` with it

## Contest workflow (manual)

**Open submissions:** set `SUBMISSIONS_OPEN` to `"true"` in the app spec and save (redeploys, no code push).

**Export bots:** see the loop in `README.md` (`GET /api/admin/submissions`, then `.../{id}/file` per team).
Use `?all=true` to list every stored upload, not just the active one.

**Mark status (optional):** `POST /api/admin/submissions/{id}/status` with `{"status":"ready"}`.

**Post standings** (replaces the whole leaderboard; rank is by `elo`; unknown team names reject everything):

```bash
curl -X POST -H "Authorization: Bearer $ADMIN_TOKEN" -H 'Content-Type: application/json' \
  -d @standings.json https://code-conquest.shaastra.org/api/admin/leaderboard
# standings.json: [{"teamName":"Foo","elo":1300,"wins":3,"losses":1,"trend":20}]
```

Matches are run offline by the organisers; the judge/runner is not part of this repo.

## Limits & rules

One `.zip` of the bot folder (needs `bot.cmd`), 1 MB max, 2 MB unzipped, 50 files, 6 uploads/team/hour,
newest 20 kept per team, one active (the first upload is activated automatically).

## Database access

Add your IP under `cc-db` → Network Access, then `psql "<connection string from the DO console>"`
(`sslmode=require`, direct port 25060, not the pooler: migrations use advisory locks).
Set the cluster's maintenance window away from contest days.

## Not done yet

- Frontend `/submit` page (still "Coming soon") and `VITE_USE_MOCKS=true` -> real submissions/leaderboard
- The SQL for submissions/leaderboard has not been exercised against a real Postgres: run the smoke test after the first deploy
