//! Platform-neutral, host-supplied privacy observations. No host calls or OS access.
use crate::Result;

/// Three-valued host observation encoded by a stable wire tag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Signal {
    #[default]
    Unknown = 0,
    No = 1,
    Yes = 2,
}
impl Signal {
    /// Decodes a wire-format privacy observation.
    ///
    /// `value` (`u8`) is the numeric signal: 0 = unknown, 1 = no, 2 = yes.
    /// Returns the corresponding `Signal`.
    ///
    /// # Errors
    ///
    /// Returns an error for any unsupported signal byte.
    pub fn decode(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Unknown),
            1 => Ok(Self::No),
            2 => Ok(Self::Yes),
            _ => Err("invalid privacy signal".into()),
        }
    }
}
/// Privacy observations supplied by the trusted host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrivacyState {
    /// Whether the host reports a privacy observation provider.
    pub provider: bool,
    /// Reported focus state.
    pub focused: Signal,
    /// Reported visibility state.
    pub visible: Signal,
    /// Reported screen-lock state.
    pub screen_locked: Signal,
}
impl PrivacyState {
    /// Encodes this privacy state into a four-byte wire representation.
    ///
    /// Returns `[u8; 4]` in provider, focus, visibility, and screen-lock order.
    pub fn encode(self) -> [u8; 4] {
        [
            self.provider as u8,
            self.focused as u8,
            self.visible as u8,
            self.screen_locked as u8,
        ]
    }

    /// Decodes the four-byte host privacy observation.
    ///
    /// `bytes` (`&[u8]`) contains the provider flag and three signal bytes.
    /// Returns the reconstructed `PrivacyState`.
    ///
    /// # Errors
    ///
    /// Returns an error for an incorrect length, invalid provider flag,
    /// or unsupported signal value.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let [provider, focused, visible, locked] = bytes else {
            return Err("expected four privacy state bytes".into());
        };
        // Accept only canonical boolean bytes at the host boundary.
        let provider = match provider {
            0 => false,
            1 => true,
            _ => return Err("invalid privacy provider flag".into()),
        };
        Ok(Self {
            provider,
            focused: Signal::decode(*focused)?,
            visible: Signal::decode(*visible)?,
            screen_locked: Signal::decode(*locked)?,
        })
    }

    /// A conservative example host policy, not a VM-mandated action.
    ///
    /// Returns `true` when the provider is available and focus or visibility
    /// is not affirmative, or the screen is explicitly locked.
    /// Unknown focus and visibility are treated conservatively.
    /// Does not modify the state or invoke a renderer.
    pub fn should_conceal(self) -> bool {
        self.provider
            && (self.focused != Signal::Yes
                || self.visible != Signal::Yes
                || self.screen_locked == Signal::Yes)
    }
}
