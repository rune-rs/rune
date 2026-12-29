/// Limits on the shape of an immutable constant.
#[derive(Debug, Clone, Copy)]
pub struct ConstLimits {
    /// Maximum nesting depth, including the root.
    pub(crate) max_depth: usize,
    /// Maximum number of nodes in one constant.
    pub(crate) max_nodes: usize,
}

impl ConstLimits {
    /// Default constant limits.
    pub const DEFAULT: Self = Self {
        max_depth: 128,
        max_nodes: 1 << 16,
    };

    /// Construct constant limits using [`Self::DEFAULT`].
    #[inline]
    pub const fn new() -> Self {
        Self::DEFAULT
    }

    /// Maximum nesting depth, including the root.
    #[inline]
    pub const fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Set the maximum nesting depth, including the root.
    #[inline]
    pub const fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// Maximum number of nodes in one constant.
    #[inline]
    pub const fn max_nodes(&self) -> usize {
        self.max_nodes
    }

    /// Set the maximum number of nodes in one constant.
    #[inline]
    pub const fn with_max_nodes(mut self, max_nodes: usize) -> Self {
        self.max_nodes = max_nodes;
        self
    }
}

impl Default for ConstLimits {
    #[inline]
    fn default() -> Self {
        Self::DEFAULT
    }
}
