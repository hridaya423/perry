#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeInstallationSource {
    Bundled,
    OfficialCli,
    Local,
}

impl RuntimeInstallationSource {
    pub const ALL: [RuntimeInstallationSource; 3] = [Self::Bundled, Self::OfficialCli, Self::Local];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::OfficialCli => "officialCLI",
            Self::Local => "local",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.raw_value() == raw)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeInstallationIdentity {
    pub source: RuntimeInstallationSource,
    pub version: Option<String>,
    pub executable_path: Option<String>,
    pub artifact_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeInstallationStatus {
    NotApplicable(RuntimeInstallationSource),
    Verified(RuntimeInstallationIdentity),
    Unverified { reason: String },
}

impl RuntimeInstallationStatus {
    pub fn is_usable(&self) -> bool {
        !matches!(self, Self::Unverified { .. })
    }

    pub fn explanation(&self) -> String {
        match self {
            Self::NotApplicable(source) => {
                format!("installation verification is not applicable to {}", source.raw_value())
            }
            Self::Verified(_) => "installation identity is verified".into(),
            Self::Unverified { reason } if reason.is_empty() => "installation identity is unverified".into(),
            Self::Unverified { reason } => format!("installation identity is unverified: {reason}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeAuthenticationStatus {
    NotRequired,
    Configured,
    Authenticated,
    Missing,
    Invalid { reason: String },
    Unknown { reason: String },
}

impl RuntimeAuthenticationStatus {
    pub fn is_usable(&self) -> bool {
        matches!(self, Self::NotRequired | Self::Configured | Self::Authenticated)
    }

    pub fn explanation(&self) -> String {
        match self {
            Self::NotRequired => "authentication is not required".into(),
            Self::Configured => "credential is configured but has not been verified by the provider".into(),
            Self::Authenticated => "authenticated".into(),
            Self::Missing => "authentication is missing".into(),
            Self::Invalid { reason } if reason.is_empty() => "authentication is invalid".into(),
            Self::Invalid { reason } => format!("authentication is invalid: {reason}"),
            Self::Unknown { reason } if reason.is_empty() => "authentication status is unknown".into(),
            Self::Unknown { reason } => format!("authentication status is unknown: {reason}"),
        }
    }

    pub fn unknown(reason: impl Into<String>) -> Self {
        Self::Unknown { reason: reason.into() }
    }
}
