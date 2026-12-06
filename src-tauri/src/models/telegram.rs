use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct TelegramUserInfo {
    pub id: i64,
    pub first_name: String,
    pub last_name: Option<String>,
    pub username: Option<String>,
    pub phone: Option<String>,
    pub is_premium: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelegramAuthStatusResponse {
    pub connected: bool,
    pub status: String, // "disconnected", "qr_pending", "code_pending", "password_pending", "connected"
    pub user: Option<TelegramUserInfo>,
    #[serde(default)]
    pub personal_bot: Option<crate::models::provisioning::PersonalBotInfo>,
    #[serde(default)]
    pub active_account_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelegramQrResponse {
    pub qr_uri: String,
    pub qr_svg: String,
    pub expires_in: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StartQrRequest {
    #[serde(default)]
    pub add_account: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhoneLoginRequest {
    pub phone: String,
    #[serde(default)]
    pub add_account: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CodeLoginRequest {
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PasswordLoginRequest {
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelegramAuthActionResponse {
    pub status: String,
    pub message: String,
    pub user: Option<TelegramUserInfo>,
    pub hint: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelegramAccountSummary {
    pub account_id: String,
    pub telegram_user_id: i64,
    pub display_name: String,
    pub username: Option<String>,
    pub phone_label: Option<String>,
    pub connected: bool,
    pub active: bool,
    pub last_used_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelegramAccountsListResponse {
    pub owner_id: String,
    pub active_account_id: Option<String>,
    pub accounts: Vec<TelegramAccountSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SwitchAccountRequest {
    pub account_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReconnectAccountRequest {
    pub account_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DisconnectAccountRequest {
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub remove_all: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SetOwnerRequest {
    pub owner_id: Option<String>,
}
