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

#![cfg_attr(docsrs, feature(doc_cfg))]
#![deny(missing_docs)]

//! Request-scoped key-value pairs and [W3C Baggage](https://www.w3.org/TR/baggage/) propagation.
//!
//! The optional `serde` feature serializes and deserializes string maps without wire properties.
//! Reading or changing a snapshot does not require an active trace or an async runtime.
//! With the `scopes` feature, use `scopes::Scope::bind(bag)` for a synchronous block. For async
//! work, import `scopes::ScopedExt` and use `work().bind(bag).await`.
//!
//! Treat incoming values and their properties as untrusted. Select the fields that may be logged,
//! attached to a span, or forwarded across a trust boundary. Nothing is exported automatically.
//!
//! # Examples
//!
//! ```
//! use baggage::Baggage;
//!
//! let request = Baggage::from([("request_id", "r-42")]);
//! let outgoing = request.clone().with("region", "west coast").to_header()?;
//!
//! assert_eq!(outgoing, "request_id=r-42,region=west%20coast");
//! assert_eq!(request.get("region"), None);
//! # Ok::<(), baggage::HeaderError>(())
//! ```

use std::borrow::Cow;
use std::fmt;
use std::fmt::Write;
use std::sync::Arc;

mod header;
#[cfg(feature = "scopes")]
mod scopes;

pub use self::header::BAGGAGE;
pub use self::header::HeaderError;
pub use self::header::MAX_BYTES;
pub use self::header::MAX_MEMBERS;

/// An ordered set of case-sensitive string keys and values associated with a request.
///
/// Each key has one value. Replacing a key keeps its original position. Keys and values can be
/// static strings or owned `String`s. Local data has no HTTP size or character restrictions.
/// [`Self::to_header`] checks those restrictions when you send data over the wire.
///
/// Cloning shares the snapshot until either copy is modified. Iteration borrows string pairs.
/// [`Self::properties`] exposes the separate wire metadata.
/// Equality ignores member order but includes each member's properties in wire order.
#[derive(Clone, Default)]
pub struct Baggage {
    storage: Storage,
}

impl fmt::Debug for Baggage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl PartialEq for Baggage {
    fn eq(&self, other: &Self) -> bool {
        self.shares_storage(other)
            || (self.len() == other.len()
                && (0..self.len()).all(|i| {
                    let m = self.member_at(i);
                    other.find(m.key.as_bytes()).is_some_and(|(_, n)| {
                        m.value.as_bytes() == n.value.as_bytes() && m.properties == n.properties
                    })
                }))
    }
}

impl Eq for Baggage {}

#[derive(Clone, Debug)]
struct Member {
    key: Text,
    value: Text,
    properties: Option<Arc<[Property]>>,
}

impl Member {
    fn new(key: Text, value: Text, properties: Vec<Property>) -> Self {
        Self {
            key,
            value,
            properties: (!properties.is_empty()).then(|| Arc::from(properties)),
        }
    }

    fn properties(&self) -> &[Property] {
        self.properties.as_deref().unwrap_or_default()
    }

    fn displayed(key: impl AsRef<str>, value: impl fmt::Display) -> Self {
        Self {
            key: Text::from_str(key.as_ref()),
            value: Text::from_display(&value),
            properties: None,
        }
    }

    fn from_pair(
        (key, value): (impl Into<Cow<'static, str>>, impl Into<Cow<'static, str>>),
    ) -> Self {
        Self {
            key: Text::from_cow(key.into()),
            value: Text::from_cow(value.into()),
            properties: None,
        }
    }
}

fn upsert(entries: &mut Vec<Member>, member: Member) {
    if let Some(old) = entries
        .iter_mut()
        .find(|m| m.key.as_bytes() == member.key.as_bytes())
    {
        *old = member;
    } else {
        entries.push(member);
    }
}

const MAX_DEPTH: usize = 4;

struct Delta {
    base: Baggage,
    member: Member,
    index: usize,
    depth: usize,
}

#[derive(Clone, Default)]
enum Storage {
    #[default]
    Empty,
    Flat(Arc<[Member]>),
    Delta(Arc<Delta>),
}

const STACK_MEMBERS: usize = 8;

pub(crate) struct Builder {
    inline: [Option<Member>; STACK_MEMBERS],
    len: usize,
    spill: Vec<Member>,
}

impl Builder {
    fn new() -> Self {
        Self {
            inline: [const { None }; STACK_MEMBERS],
            len: 0,
            spill: Vec::new(),
        }
    }

    fn push(&mut self, member: Member) {
        if !self.spill.is_empty() {
            upsert(&mut self.spill, member);
            return;
        }
        if let Some(old) = self.inline[..self.len]
            .iter_mut()
            .flatten()
            .find(|m| m.key.as_bytes() == member.key.as_bytes())
        {
            *old = member;
        } else if self.len < STACK_MEMBERS {
            self.inline[self.len] = Some(member);
            self.len += 1;
        } else {
            self.spill.reserve(STACK_MEMBERS + 1);
            self.spill
                .extend(self.inline.iter_mut().map(|slot| slot.take().unwrap()));
            self.spill.push(member);
        }
    }

    fn finish(mut self) -> Baggage {
        if self.len == 0 {
            return Baggage::new();
        }
        let entries = if self.spill.is_empty() {
            (0..self.len)
                .map(|i| self.inline[i].take().unwrap())
                .collect()
        } else {
            Arc::from(self.spill)
        };
        Baggage {
            storage: Storage::Flat(entries),
        }
    }
}

const INLINE_CAP: usize = 3 * size_of::<usize>() - 2;
const STACK_FMT_CAP: usize = 256;

#[derive(Clone, Debug)]
enum Text {
    Static(&'static str),
    Inline { len: u8, buf: [u8; INLINE_CAP] },
    Shared(Arc<str>),
}

impl Text {
    fn from_cow(cow: Cow<'static, str>) -> Self {
        match cow {
            Cow::Borrowed(s) => Self::Static(s),
            Cow::Owned(s) if s.len() <= INLINE_CAP => Self::from_str(&s),
            Cow::Owned(s) => Self::Shared(Arc::from(s)),
        }
    }

    fn from_str(s: &str) -> Self {
        if s.len() > INLINE_CAP {
            return Self::Shared(Arc::from(s));
        }
        let mut buf = [0; INLINE_CAP];
        buf[..s.len()].copy_from_slice(s.as_bytes());
        Self::Inline {
            len: s.len() as u8,
            buf,
        }
    }

    fn from_display(value: &impl fmt::Display) -> Self {
        let mut out = StackFmt {
            buf: [0; STACK_FMT_CAP],
            len: 0,
            shared: None,
            spill: String::new(),
        };
        write!(out, "{value}").expect("Display returned an error");
        if let Some(s) = out.shared {
            Self::Shared(s)
        } else if !out.spill.is_empty() {
            Self::Shared(Arc::from(out.spill))
        } else if out.len <= INLINE_CAP {
            Self::Inline {
                len: out.len as u8,
                buf: *out.buf.first_chunk().unwrap(),
            }
        } else {
            Self::Shared(Arc::from(out.buffered()))
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Static(s) => s,
            Self::Inline { len, buf } => str::from_utf8(&buf[..usize::from(*len)]).unwrap(),
            Self::Shared(s) => s,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Static(s) => s.as_bytes(),
            Self::Inline { len, buf } => &buf[..usize::from(*len)],
            Self::Shared(s) => s.as_bytes(),
        }
    }

    fn to_cow(&self) -> Cow<'static, str> {
        match self {
            Self::Static(s) => Cow::Borrowed(s),
            _ => Cow::Owned(self.as_str().to_owned()),
        }
    }
}

struct StackFmt {
    buf: [u8; STACK_FMT_CAP],
    len: usize,
    // A single large write can go straight into the final allocation.
    shared: Option<Arc<str>>,
    spill: String,
}

impl StackFmt {
    fn buffered(&self) -> &str {
        str::from_utf8(&self.buf[..self.len]).unwrap()
    }
}

impl fmt::Write for StackFmt {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if let Some(first) = self.shared.take() {
            self.spill.reserve(first.len() + s.len());
            self.spill.push_str(&first);
        } else if self.spill.is_empty() {
            let end = self.len + s.len();
            if end <= STACK_FMT_CAP {
                self.buf[self.len..end].copy_from_slice(s.as_bytes());
                self.len = end;
                return Ok(());
            }
            if self.len == 0 {
                self.shared = Some(Arc::from(s));
                return Ok(());
            }
            let mut spill = String::with_capacity(end);
            spill.push_str(self.buffered());
            self.spill = spill;
        }
        self.spill.push_str(s);
        Ok(())
    }
}

/// Metadata attached to a single baggage member.
///
/// A flag such as `;sampled` has no value. A property such as `;label=` has an empty value.
/// The meaning of a property is up to the applications exchanging it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    /// The property name, subject to the same HTTP token rules as a member key.
    pub key: Cow<'static, str>,
    /// The decoded value, or `None` for a flag.
    pub value: Option<Cow<'static, str>>,
}

impl Property {
    /// Creates a property with a value.
    pub fn new(key: impl Into<Cow<'static, str>>, value: impl Into<Cow<'static, str>>) -> Self {
        Self {
            key: key.into(),
            value: Some(value.into()),
        }
    }

    /// Creates a property without a value.
    pub fn flag(key: impl Into<Cow<'static, str>>) -> Self {
        Self {
            key: key.into(),
            value: None,
        }
    }
}

impl Baggage {
    /// Creates an empty snapshot without allocating.
    pub const fn new() -> Self {
        Self {
            storage: Storage::Empty,
        }
    }

    fn shares_storage(&self, other: &Self) -> bool {
        match (&self.storage, &other.storage) {
            (Storage::Empty, Storage::Empty) => true,
            (Storage::Flat(a), Storage::Flat(b)) => Arc::ptr_eq(a, b),
            (Storage::Delta(a), Storage::Delta(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub(crate) fn member_at(&self, index: usize) -> &Member {
        match &self.storage {
            Storage::Empty => unreachable!(),
            Storage::Flat(entries) => &entries[index],
            Storage::Delta(delta) if delta.index == index => &delta.member,
            Storage::Delta(delta) => delta.base.member_at(index),
        }
    }

    fn find(&self, key: &[u8]) -> Option<(usize, &Member)> {
        match &self.storage {
            Storage::Empty => None,
            Storage::Flat(entries) => entries
                .iter()
                .enumerate()
                .find(|(_, m)| m.key.as_bytes() == key),
            Storage::Delta(delta) if delta.member.key.as_bytes() == key => {
                Some((delta.index, &delta.member))
            }
            Storage::Delta(delta) => delta.base.find(key),
        }
    }

    /// Returns the number of distinct keys.
    pub fn len(&self) -> usize {
        match &self.storage {
            Storage::Empty => 0,
            Storage::Flat(entries) => entries.len(),
            Storage::Delta(delta) => delta.index + 1,
        }
    }

    /// Returns whether the snapshot contains no members.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the decoded value for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.find(key.as_bytes()).map(|(_, m)| m.value.as_str())
    }

    /// Returns the properties in wire order, or `None` when the key is absent.
    pub fn properties(&self, key: &str) -> Option<&[Property]> {
        self.find(key.as_bytes()).map(|(_, m)| m.properties())
    }

    /// Returns a snapshot with `key` set to the displayed value, clearing its properties.
    #[must_use]
    pub fn with(mut self, key: impl AsRef<str>, value: impl fmt::Display) -> Self {
        self.set_member(Member::displayed(key, value));
        self
    }

    fn set_member(&mut self, member: Member) {
        let key = member.key.as_bytes();
        let depth = match &mut self.storage {
            Storage::Empty => {
                self.storage = Storage::Flat(Arc::from([member]));
                return;
            }
            Storage::Flat(entries) => {
                if let Some(index) = entries.iter().position(|m| m.key.as_bytes() == key) {
                    Arc::make_mut(entries)[index] = member;
                    return;
                }
                if entries.len() <= 2 {
                    *entries = match entries.as_ref() {
                        [a] => Arc::from([a.clone(), member]),
                        [a, b] => Arc::from([a.clone(), b.clone(), member]),
                        _ => unreachable!(),
                    };
                    return;
                }
                0
            }
            Storage::Delta(delta) if delta.member.key.as_bytes() == key => {
                if let Some(head) = Arc::get_mut(delta) {
                    head.member = member;
                } else {
                    *delta = Arc::new(Delta {
                        base: delta.base.clone(),
                        index: delta.index,
                        depth: delta.depth,
                        member,
                    });
                }
                return;
            }
            Storage::Delta(delta) => {
                if delta.depth == MAX_DEPTH || delta.base.find(key).is_some() {
                    self.compact(std::iter::once(member));
                    return;
                }
                delta.depth
            }
        };
        let index = self.len();
        self.storage = Storage::Delta(Arc::new(Delta {
            base: std::mem::take(self),
            member,
            index,
            depth: depth + 1,
        }));
    }

    fn extend_members(&mut self, mut members: impl Iterator<Item = Member>) {
        let Some(first) = members.next() else { return };
        let Some(second) = members.next() else {
            self.set_member(first);
            return;
        };
        self.compact([first, second].into_iter().chain(members));
    }

    fn compact(&mut self, members: impl Iterator<Item = Member>) {
        let mut entries = Vec::with_capacity(self.len() + members.size_hint().0);
        entries.extend((0..self.len()).map(|i| self.member_at(i).clone()));
        for member in members {
            upsert(&mut entries, member);
        }
        self.storage = Storage::Flat(Arc::from(entries));
    }

    /// Copies values and properties from `other`, replacing existing keys in place and
    /// appending new keys in their original order.
    pub fn extend_from(&mut self, other: &Self) {
        if other.is_empty() || self.shares_storage(other) {
            return;
        }
        if self.is_empty() {
            *self = other.clone();
            return;
        }
        self.extend_members((0..other.len()).map(|i| other.member_at(i).clone()));
    }

    /// Sets a value, clearing any previous properties and returning the previous value.
    pub fn insert(
        &mut self,
        key: impl Into<Cow<'static, str>>,
        value: impl Into<Cow<'static, str>>,
    ) -> Option<Cow<'static, str>> {
        self.insert_with_properties(key, value, [])
    }

    /// Sets a value and its properties, returning the previous value.
    ///
    /// ```
    /// use baggage::Baggage;
    /// use baggage::Property;
    ///
    /// let mut bag = Baggage::new();
    /// bag.insert_with_properties(
    ///     "region",
    ///     "us",
    ///     [
    ///         Property::flag("local"),
    ///         Property::new("source", "edge proxy"),
    ///     ],
    /// );
    /// assert_eq!(bag.to_header()?, "region=us;local;source=edge%20proxy");
    /// # Ok::<(), baggage::HeaderError>(())
    /// ```
    pub fn insert_with_properties(
        &mut self,
        key: impl Into<Cow<'static, str>>,
        value: impl Into<Cow<'static, str>>,
        properties: impl IntoIterator<Item = Property>,
    ) -> Option<Cow<'static, str>> {
        let key = Text::from_cow(key.into());
        let previous = self.find(key.as_bytes()).map(|(_, m)| m.value.to_cow());
        self.set_member(Member::new(
            key,
            Text::from_cow(value.into()),
            properties.into_iter().collect(),
        ));
        previous
    }

    /// Removes a member and its properties, returning the previous value.
    pub fn remove(&mut self, key: &str) -> Option<Cow<'static, str>> {
        let (pos, member) = self.find(key.as_bytes())?;
        let value = member.value.to_cow();
        self.storage = if self.len() == 1 {
            Storage::Empty
        } else {
            let entries = (0..self.len() - 1)
                .map(|i| self.member_at(if i < pos { i } else { i + 1 }).clone())
                .collect();
            Storage::Flat(entries)
        };
        Some(value)
    }

    /// Keeps only the selected members, preserving their order and properties.
    pub fn retain(&mut self, mut keep: impl FnMut(&str, &str) -> bool) {
        let mut selected = |i| {
            let m = self.member_at(i);
            keep(m.key.as_str(), m.value.as_str())
        };
        let Some(first_drop) = (0..self.len()).find(|&i| !selected(i)) else {
            return;
        };
        let mut kept = Vec::with_capacity(self.len() - 1);
        kept.extend((0..first_drop).map(|i| self.member_at(i).clone()));
        for i in first_drop + 1..self.len() {
            if selected(i) {
                kept.push(self.member_at(i).clone());
            }
        }
        self.storage = if kept.is_empty() {
            Storage::Empty
        } else {
            Storage::Flat(Arc::from(kept))
        };
    }

    /// Borrows key-value pairs in insertion order.
    pub fn iter(&self) -> Iter<'_> {
        Iter {
            baggage: self,
            index: 0,
            len: self.len(),
        }
    }
}

impl<K, V, const N: usize> From<[(K, V); N]> for Baggage
where
    K: Into<Cow<'static, str>>,
    V: Into<Cow<'static, str>>,
{
    fn from(pairs: [(K, V); N]) -> Self {
        pairs.into_iter().collect()
    }
}

impl<K, V> FromIterator<(K, V)> for Baggage
where
    K: Into<Cow<'static, str>>,
    V: Into<Cow<'static, str>>,
{
    fn from_iter<T: IntoIterator<Item = (K, V)>>(pairs: T) -> Self {
        let mut builder = Builder::new();
        for pair in pairs {
            builder.push(Member::from_pair(pair));
        }
        builder.finish()
    }
}

impl<K, V> Extend<(K, V)> for Baggage
where
    K: Into<Cow<'static, str>>,
    V: Into<Cow<'static, str>>,
{
    fn extend<T: IntoIterator<Item = (K, V)>>(&mut self, pairs: T) {
        self.extend_members(pairs.into_iter().map(Member::from_pair));
    }
}

/// Borrowed key-value pairs from [`Baggage::iter`].
#[derive(Clone, Debug)]
pub struct Iter<'a> {
    baggage: &'a Baggage,
    index: usize,
    len: usize,
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        if self.index == self.len {
            return None;
        }
        let m = self.baggage.member_at(self.index);
        self.index += 1;
        Some((m.key.as_str(), m.value.as_str()))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.len - self.index;
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for Iter<'_> {}

impl<'a> IntoIterator for &'a Baggage {
    type Item = (&'a str, &'a str);
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Baggage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Text {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Text;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string")
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Text, E> {
                Ok(Text::from_str(v))
            }

            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Text, E> {
                Ok(Text::from_cow(Cow::Owned(v)))
            }
        }

        deserializer.deserialize_string(Visitor)
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Baggage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Baggage;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of string keys to string values")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Baggage, A::Error> {
                let mut builder = Builder::new();
                while let Some((key, value)) = map.next_entry::<Text, Text>()? {
                    builder.push(Member {
                        key,
                        value,
                        properties: None,
                    });
                }
                Ok(builder.finish())
            }
        }

        deserializer.deserialize_map(Visitor)
    }
}

#[test]
fn replacing_a_shared_value_releases_it_with_the_last_original_snapshot() {
    let original = Baggage::from([("a", "1"), ("b", "2")]).with("secret", "x".repeat(1024));
    let Text::Shared(secret) = &original.member_at(2).value else {
        unreachable!();
    };
    let previous = Arc::downgrade(secret);
    let redacted = original.clone().with("d", "4").with("secret", "masked");
    drop(original);
    assert!(previous.upgrade().is_none());
    assert_eq!(redacted.get("secret"), Some("masked"));
}
