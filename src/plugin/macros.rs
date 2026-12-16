// Format the source only on failure, and keep release panics source-free.
macro_rules! assert_rule {
    ($state:expr, $condition:expr, $($message:tt)+) => {
        #[cfg(debug_assertions)]
        assert!($condition, "{}\n  {}", format_args!($($message)+), $state.diagnostic_context());
        #[cfg(not(debug_assertions))]
        assert!($condition, $($message)+);
    };
}
