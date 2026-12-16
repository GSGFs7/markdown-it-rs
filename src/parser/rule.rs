//! Shared ordering builder implementation for parser rule chains.

// Keep diagnostic names attached through sorting, then split them out of
// the dispatch entries. Release registration stores just the rule functions.
#[cfg(debug_assertions)]
pub(crate) type RegisteredRule<F> = (std::borrow::Cow<'static, str>, F);
#[cfg(not(debug_assertions))]
pub(crate) type RegisteredRule<F> = F;

macro_rules! rule_builder {
    ($var: ident, $item: ty) => {
        /// Adjust positioning of a newly added rule in the chain.
        pub struct RuleBuilder<'a> {
            item: &'a mut crate::common::ruler::RuleItem<crate::common::RuleMark, $item>,
        }

        impl<'a> RuleBuilder<'a> {
            pub(crate) fn new(
                item: &'a mut crate::common::ruler::RuleItem<crate::common::RuleMark, $item>,
            ) -> Self {
                Self { item }
            }

            /// Place this rule before the rule of type `U` (if present).
            pub fn before<U: $var>(self) -> Self {
                self.item.before(crate::common::RuleMark::of::<U>());
                self
            }

            /// Place this rule before any rule identified by `mark` (if present).
            pub fn before_mark(self, mark: crate::common::RuleMark) -> Self {
                self.item.before(mark);
                self
            }

            /// Place this rule before any rule with alias `name` (if present).
            pub fn before_named(self, name: impl Into<std::sync::Arc<str>>) -> Self {
                self.before_mark(crate::common::RuleMark::named(name))
            }

            /// Place this rule after the rule of type `U` (if present).
            pub fn after<U: $var>(self) -> Self {
                self.item.after(crate::common::RuleMark::of::<U>());
                self
            }

            /// Place this rule after any rule identified by `mark` (if present).
            pub fn after_mark(self, mark: crate::common::RuleMark) -> Self {
                self.item.after(mark);
                self
            }

            /// Place this rule after any rule with alias `name` (if present).
            pub fn after_named(self, name: impl Into<std::sync::Arc<str>>) -> Self {
                self.after_mark(crate::common::RuleMark::named(name))
            }

            /// Place this rule as early as possible while honoring dependencies.
            pub fn before_all(self) -> Self {
                self.item.before_all();
                self
            }

            /// Place this rule as late as possible while honoring dependencies.
            pub fn after_all(self) -> Self {
                self.item.after_all();
                self
            }

            /// Attach type `U` as an additional ordering alias for this rule.
            pub fn alias<U: $var>(self) -> Self {
                self.item.alias(crate::common::RuleMark::of::<U>());
                self
            }

            /// Attach `mark` as an additional ordering alias for this rule.
            pub fn alias_mark(self, mark: crate::common::RuleMark) -> Self {
                self.item.alias(mark);
                self
            }

            /// Attach `name` as an additional ordering alias for this rule.
            pub fn alias_named(self, name: impl Into<std::sync::Arc<str>>) -> Self {
                self.alias_mark(crate::common::RuleMark::named(name))
            }

            /// Require the rule of type `U` to be present.
            ///
            /// # Panics
            ///
            /// Panics when rule chains are compiled if `U` is missing.
            pub fn require<U: $var>(self) -> Self {
                self.item.require(crate::common::RuleMark::of::<U>());
                self
            }

            /// Require the rule identified by `mark` to be present.
            ///
            /// # Panics
            ///
            /// Panics when rule chains are compiled if `mark` is missing.
            pub fn require_mark(self, mark: crate::common::RuleMark) -> Self {
                self.item.require(mark);
                self
            }

            /// Require the rule named `name` to be present.
            ///
            /// # Panics
            ///
            /// Panics when rule chains are compiled if `name` is missing.
            pub fn require_named(self, name: impl Into<std::sync::Arc<str>>) -> Self {
                self.require_mark(crate::common::RuleMark::named(name))
            }
        }
    };
}

pub(crate) use rule_builder;
