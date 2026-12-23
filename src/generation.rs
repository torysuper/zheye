//! Model-dependent request settings. Unset fields are omitted on the wire.
use crate::model::AiConfig;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Thinking {
    #[default]
    Default,
    Off,
    Adaptive,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl Thinking {
    const ALL: &[Self] = &[
        Self::Default,
        Self::Adaptive,
        Self::Off,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::XHigh,
        Self::Max,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "disabled",
            Self::Adaptive => "adaptive",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|t| t.key() == key)
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Chat,
    M2,
    M3,
    Depth,
    Flash,
    OtherMessages,
}

impl Profile {
    pub fn choices(self) -> &'static [Thinking] {
        use Thinking::*;
        match self {
            Self::Chat => &[Default, Low, Medium, High],
            Self::M2 => &[Default],
            Self::M3 => &[Default, Adaptive, Off],
            Self::Depth => &[Default, Low, Medium, High, XHigh, Max],
            Self::Flash | Self::OtherMessages => Thinking::ALL,
        }
    }

    // Sampling values are stored as hundredths so 0 is distinct from provider default.
    pub fn temperature_max(self, mode: Thinking) -> Option<u16> {
        match self {
            Self::Depth | Self::M3 => None,
            Self::Flash if mode != Thinking::Off => None,
            _ => Some(200),
        }
    }

    pub fn top_p_min(self, mode: Thinking) -> Option<u16> {
        match self {
            Self::Depth | Self::M3 => None,
            Self::Flash if mode == Thinking::Off => None,
            Self::Flash => Some(95),
            _ => Some(0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Generation {
    pub thinking: Thinking,
    pub max_tokens: u32,
    pub timeout_secs: u32,
    pub temperature: Option<u16>,
    pub top_p: Option<u16>,
}

impl Default for Generation {
    fn default() -> Self {
        Self {
            thinking: Thinking::Default,
            max_tokens: 0,
            timeout_secs: 45,
            temperature: None,
            top_p: None,
        }
    }
}

impl Generation {
    pub fn normalize(&mut self, profile: Profile) {
        if !profile.choices().contains(&self.thinking) {
            self.thinking = Thinking::Default;
        }
        self.timeout_secs = self.timeout_secs.clamp(5, 600);
        self.temperature = self
            .temperature
            .zip(profile.temperature_max(self.thinking))
            .map(|(v, max)| v.min(max));
        self.top_p = self
            .top_p
            .zip(profile.top_p_min(self.thinking))
            .map(|(v, min)| v.clamp(min, 100));
    }
}

impl AiConfig {
    pub fn messages_api(&self) -> bool {
        self.provider == "MiniMax"
    }

    pub fn model_for(&self, image: bool) -> &str {
        if image {
            &self.vision_model
        } else {
            self.text_model()
        }
    }

    pub fn profile(&self, image: bool) -> Profile {
        if !self.messages_api() {
            return Profile::Chat;
        }
        match self.model_for(image).trim().to_ascii_lowercase().as_str() {
            "minimax-m3" => Profile::M3,
            "minimax-m4"
            | "minimax-m4-highspeed"
            | "minimax-internal-model"
            | "minimax-m3.1-flash" => Profile::Depth,
            "deepseek-flash" => Profile::Flash,
            id if id.starts_with("minimax-m2") => Profile::M2,
            _ => Profile::OtherMessages,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_model_drops_incompatible_overrides() {
        let mut ai = AiConfig {
            provider: "MiniMax".into(),
            model: "MiniMax-M3".into(),
            vision_model: "MiniMax-M4".into(),
            ..Default::default()
        };
        ai.generation[0].thinking = Thinking::Off;
        ai.generation[1].thinking = Thinking::Low;
        ai.generation[1].temperature = Some(50);
        ai.generation[1].top_p = Some(30);
        ai.normalize();
        assert_eq!(ai.generation[0].thinking, Thinking::Off);
        assert_eq!(ai.generation[1].thinking, Thinking::Low);
        assert_eq!(ai.generation[1].temperature, None);
        assert_eq!(ai.generation[1].top_p, None);
        std::mem::swap(&mut ai.model, &mut ai.vision_model);
        ai.normalize();
        assert_eq!(ai.generation[0].thinking, Thinking::Default);
        assert_eq!(ai.generation[1].thinking, Thinking::Default);
    }

    #[test]
    fn flash_only_allows_sampling_for_the_selected_mode() {
        let mut options = Generation {
            temperature: Some(0),
            top_p: Some(32),
            ..Default::default()
        };
        options.normalize(Profile::Flash);
        assert_eq!((options.temperature, options.top_p), (None, Some(95)));
        options.thinking = Thinking::Off;
        options.temperature = Some(0);
        options.normalize(Profile::Flash);
        assert_eq!((options.temperature, options.top_p), (Some(0), None));
    }
}
