// Copyright 2026 MonoTelemetry Developers
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use scopes::Binding;
use scopes::Key;
use scopes::Scope;

use crate::Baggage;

static CURRENT: Key<Baggage> = Key::new();

impl From<Baggage> for Binding {
    fn from(bag: Baggage) -> Self {
        CURRENT.value(bag)
    }
}

impl Baggage {
    /// Hides inherited baggage while preserving other scope bindings.
    /// Both `current()` and `from_scope()` return `None` for this binding.
    /// Binding `Baggage::new()` instead returns `Some` with an empty snapshot.
    pub const UNSET: Binding = CURRENT.unset();

    /// Borrows the baggage in this scope, if present.
    pub fn from_scope(scope: &Scope) -> Option<&Self> {
        scope.get(&CURRENT)
    }

    /// Clones the active baggage, if present.
    ///
    /// Use `scopes::Scope::bind` for a synchronous block. Drop the guard before awaiting.
    /// For async work, import `scopes::ScopedExt` and call `bind` on the future.
    /// Each poll uses the supplied snapshot and restores the caller's Baggage on return.
    ///
    /// ```
    /// use baggage::Baggage;
    /// use scopes::ScopedExt;
    ///
    /// # let example = async {
    /// let bag = Baggage::current()
    ///     .unwrap_or_default()
    ///     .with("request_id", "r-42");
    /// let work = async { Baggage::current() };
    /// let seen = work.bind(bag).await;
    ///
    /// assert_eq!(seen.unwrap().get("request_id"), Some("r-42"));
    /// assert!(Baggage::current().is_none());
    /// # };
    /// # let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    /// # assert!(std::future::Future::poll(std::pin::pin!(example), &mut cx).is_ready());
    /// ```
    #[inline]
    pub fn current() -> Option<Self> {
        CURRENT.get()
    }
}
