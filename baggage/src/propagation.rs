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

use std::borrow::Cow;

use scopes::Binding;
use scopes::Key;
use scopes::Scope;
use scopes::ScopeGuard;

use crate::BAGGAGE;
use crate::Baggage;

static CURRENT: Key<Baggage> = Key::new();

impl From<Baggage> for Binding {
    fn from(bag: Baggage) -> Self {
        CURRENT.value(bag)
    }
}

impl Baggage {
    /// Borrows the snapshot in this scope, or an empty one outside a binding.
    pub fn from_scope(scope: &Scope) -> &Self {
        static EMPTY: Baggage = Baggage::new();
        scope.get(&CURRENT).unwrap_or(&EMPTY)
    }

    /// Reads the active snapshot, or an empty one outside a binding.
    pub fn current() -> Self {
        CURRENT.get().unwrap_or_default()
    }

    /// Shadows this key until the guard drops. Drop the guard before awaiting.
    pub fn bind(self) -> ScopeGuard {
        Binding::from(self).bind()
    }
}

/// Merges incoming members into a derived scope, keeping local values and properties.
pub fn receive<'a, I>(base: &Scope, values: impl Fn(&'static str) -> I) -> Scope
where
    I: IntoIterator<Item = &'a [u8]>,
{
    let Ok(mut incoming) = Baggage::extract(values(BAGGAGE)) else {
        return base.clone();
    };
    let local = Baggage::from_scope(base);
    incoming.retain(|k, _| local.get(k).is_none());
    if incoming.is_empty() {
        return base.clone();
    }
    let mut local = local.clone();
    local.extend_from(&incoming);
    base.with(local)
}

/// Appends missing members to existing header values. Returns nothing if unchanged or over limit.
pub fn inject<'a, 's, I>(
    scope: &'s Scope,
    values: impl Fn(&'static str) -> I,
) -> Option<(&'static str, Cow<'s, str>)>
where
    I: IntoIterator<Item = &'a [u8]>,
{
    Baggage::from_scope(scope)
        .merge_headers(values(BAGGAGE))
        .map(|v| (BAGGAGE, Cow::Owned(v)))
}
