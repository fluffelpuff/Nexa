//! Optional trusted renderer extension. This module is a host utility, not an app API.
//! The guest only publishes a sensitive bit; native/WASM hosts can choose any policy.
use crate::privacy::PrivacyState;

/// Host-side protection choice for sensitive rendered content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Protection {
    #[default]
    Restore,
    Hide,
    Blur(u8),
    Pixelate(u8),
    Redact,
}

/// A provider never receives the actual secret, only a handle to renderer content.
pub struct SensitiveContent {
    pub node: u16,
    action: Protection,
}
impl SensitiveContent {
    /// Creates a renderer handle with no active protection.
    ///
    /// `node` (`u16`) identifies the renderer content without exposing its value.
    /// Returns a `SensitiveContent` handle initialized to `Protection::Restore`.
    pub fn new(node: u16) -> Self {
        Self {
            node,
            action: Protection::Restore,
        }
    }

    /// Records a request to hide the associated renderer content.
    /// Mutates this handle only; returns `()`.
    pub fn hide(&mut self) {
        self.action = Protection::Hide;
    }

    /// Records a blur request for the associated renderer content.
    ///
    /// `radius` (`u8`) is clamped to the supported range 1 through 64.
    /// Mutates the protection action and returns `()`.
    pub fn blur(&mut self, radius: u8) {
        self.action = Protection::Blur(radius.clamp(1, 64));
    }

    /// Records a pixelation request for the associated renderer content.
    ///
    /// `size` (`u8`) is the block size, clamped to 1 through 64.
    /// Mutates the protection action and returns `()`.
    pub fn pixelate(&mut self, size: u8) {
        self.action = Protection::Pixelate(size.clamp(1, 64));
    }

    /// Records a request to redact the associated renderer content.
    /// Mutates the protection action and returns `()`.
    pub fn redact(&mut self) {
        self.action = Protection::Redact;
    }

    /// Clears the previous protection request by selecting restoration.
    /// Mutates the protection action and returns `()`.
    pub fn restore(&mut self) {
        self.action = Protection::Restore;
    }

    /// Returns the currently recorded `Protection` without applying it.
    pub fn action(&self) -> Protection {
        self.action
    }
}
/// Trusted renderer policy that selects protection for sensitive content.
pub trait PrivacyProvider {
    /// Selects a renderer protection policy for sensitive content.
    ///
    /// `content` (`&mut SensitiveContent`) is the opaque renderer handle to update.
    /// `state` (`PrivacyState`) is the host-supplied privacy observation.
    /// Returns `()`; implementations may mutate the handle and have
    /// provider-specific side effects.
    fn protect(&self, content: &mut SensitiveContent, state: PrivacyState);
}

/// Evaluates the optional trusted provider for a renderer node.
///
/// `provider` (`Option<&dyn PrivacyProvider>`) is the optional host policy.
/// `state` (`PrivacyState`) supplies current privacy observations.
/// `node` (`u16`) identifies the renderer content.
/// `sensitive` (`bool`) determines whether the policy is consulted.
/// Returns the selected `Protection`, or `Restore` when no policy is applied.
/// May invoke provider-defined code when the node is marked sensitive.
pub fn action(
    provider: Option<&dyn PrivacyProvider>,
    state: PrivacyState,
    node: u16,
    sensitive: bool,
) -> Protection {
    let mut handle = SensitiveContent::new(node);
    // Only marked nodes reach the provider; the secret itself is not passed.
    if sensitive {
        if let Some(provider) = provider {
            provider.protect(&mut handle, state);
        }
    }
    handle.action()
}
