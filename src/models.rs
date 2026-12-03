use serde::{Deserialize, Serialize};
use sqlx::FromRow;

// ---------- database rows ----------

#[derive(Debug, FromRow)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub mail: String,
    pub display_name: String,
    pub password_hash: String,
    pub verified: bool,
    /// ISO-8601 UTC, formatted by SQLite.
    pub created_at: String,
}

#[derive(Debug, FromRow)]
pub struct TeamRow {
    pub id: i64,
    pub name: String,
    pub captain_id: i64,
    pub invites_sent: i64,
    pub created_at: String,
}

#[derive(Debug, FromRow)]
pub struct TeamMemberRow {
    pub name: String,
    pub mail: String,
    pub role: String,
    pub invited_at: Option<i64>,
    /// Whether this person has a verified account (captains always do once verified).
    pub joined: bool,
}

// ---------- requests (field names match frontend/src/api/types.ts) ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignupBody {
    pub username: String,
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub display_name: String,
    pub team: TeamBody,
}

/// Team details sent with signup. The signing-up user becomes the captain;
/// `members` are the other 1-2 teammates.
#[derive(Deserialize)]
pub struct TeamBody {
    pub name: String,
    pub members: Vec<TeammateBody>,
}

#[derive(Deserialize)]
pub struct TeammateBody {
    pub name: String,
    pub email: String,
}

/// `email` may also be the username.
#[derive(Deserialize)]
pub struct LoginBody {
    pub email: String,
    pub password: String,
}

/// A teammate creating their own login. `email` must be the address they were invited with.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinBody {
    pub username: String,
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub display_name: String,
}

#[derive(Deserialize)]
pub struct OtpSendBody {
    pub email: String,
}

#[derive(Deserialize)]
pub struct OtpVerifyBody {
    pub email: String,
    pub code: String,
}

// ---------- responses ----------

#[derive(Serialize)]
pub struct MessageResponse {
    pub ok: bool,
    pub message: String,
}

impl MessageResponse {
    pub fn new(message: impl Into<String>) -> Self {
        Self { ok: true, message: message.into() }
    }
}

/// Public user shape, matches `User` in frontend/src/api/types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicUser {
    pub id: String,
    pub username: String,
    pub email: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    pub created_at: String,
}

impl PublicUser {
    pub fn new(u: &User, team_id: Option<i64>) -> Self {
        Self {
            id: u.id.to_string(),
            username: u.name.clone(),
            email: u.mail.clone(),
            display_name: if u.display_name.is_empty() { u.name.clone() } else { u.display_name.clone() },
            team_id: team_id.map(|id| id.to_string()),
            created_at: u.created_at.clone(),
        }
    }
}

/// Matches `Team` in frontend/src/api/types.ts. Match stats stay at their
/// starting values until matches are played.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicTeam {
    pub id: String,
    pub name: String,
    pub members: Vec<PublicTeamMember>,
    pub elo: i64,
    pub rank: Option<i64>,
    pub wins: i64,
    pub losses: i64,
    pub created_at: String,
}

#[derive(Serialize)]
pub struct PublicTeamMember {
    pub name: String,
    pub email: String,
    pub role: String,
    /// Teammates only: whether their invite email has gone out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invited: Option<bool>,
    /// Teammates only: whether they've created and verified their own account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joined: Option<bool>,
}

impl PublicTeam {
    pub fn new(team: TeamRow, members: Vec<TeamMemberRow>) -> Self {
        Self {
            id: team.id.to_string(),
            name: team.name,
            members: members
                .into_iter()
                .map(|m| PublicTeamMember {
                    invited: (m.role == "member").then_some(m.invited_at.is_some()),
                    joined: (m.role == "member").then_some(m.joined),
                    name: m.name,
                    email: m.mail,
                    role: m.role,
                })
                .collect(),
            elo: STARTING_ELO,
            rank: None,
            wins: 0,
            losses: 0,
            created_at: team.created_at,
        }
    }
}

pub const STARTING_ELO: i64 = 1200;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthResponse {
    pub user: PublicUser,
    pub token: String,
    pub expires_in: u64,
}
