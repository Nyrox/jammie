use crate::common::*;
use crate::playback::StreamQuality;

dto! {
    #[cfg_attr(test, ts(optional_fields))]
    pub struct SetupRequest {
        pub username: String,
        pub password: String,
        pub device_name: Option<String>,
        pub platform: Option<String>,
    }

    #[cfg_attr(test, ts(optional_fields))]
    pub struct LoginRequest {
        pub username: String,
        pub password: String,
        /// Shown in the device list, e.g. "Firefox on Linux", "Pixel 9".
        pub device_name: Option<String>,
        /// web | desktop | android | ios | cli | other
        pub platform: Option<String>,
    }

    /// The token is shown once. Web clients also receive it as an HttpOnly cookie.
    pub struct LoginResponse {
        pub token: String,
        pub device: Device,
    }

    pub struct DeviceSettings {
        pub stream_quality: StreamQuality,
        pub offline_quality: StreamQuality,
    }

    pub struct Device {
        pub id: Id,
        pub name: String,
        pub platform: String,
        pub created_at: i64,
        pub last_seen_at: Option<i64>,
        pub last_ip: Option<String>,
        pub user_agent: Option<String>,
        /// The device making this request.
        pub current: bool,
        pub online: bool,
        pub settings: DeviceSettings,
        pub pin_count: i32,
        pub sync_cursor: i64,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct UpdateDevice {
        pub name: Option<String>,
        pub settings: Option<DeviceSettings>,
    }

    pub struct ChangePassword {
        pub current_password: String,
        pub new_password: String,
    }

    pub struct Me {
        pub username: String,
        pub device: Device,
    }

    /// Short-lived token for media URLs (`?token=`), e.g. for casting or external players.
    pub struct MediaToken {
        pub token: String,
        pub expires_at: i64,
    }
}
