/// Limits on the shape of an immutable constant.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct ConstLimits {
    /// Maximum nesting depth, including the root.
    pub max_depth: usize,
    /// Maximum number of nodes in one constant.
    pub max_nodes: usize,
}

impl ConstLimits {
    /// Default constant limits.
    pub const DEFAULT: Self = Self {
        max_depth: 128,
        max_nodes: 1 << 16,
    };
}

impl Default for ConstLimits {
    #[inline]
    fn default() -> Self {
        Self::DEFAULT
    }
}
