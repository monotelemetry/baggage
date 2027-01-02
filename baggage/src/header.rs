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
use std::fmt;

use crate::Baggage;
use crate::Builder;
use crate::Member;
use crate::Property;
use crate::Text;

/// The lowercase HTTP field name for W3C Baggage.
pub const BAGGAGE: &str = "baggage";

/// Maximum number of members in a W3C Baggage header.
pub const MAX_MEMBERS: usize = 64;

/// Maximum encoded field size in bytes, including separators and properties.
pub const MAX_BYTES: usize = 8192;

/// A W3C Baggage header encoding or decoding error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HeaderError {
    /// A member or property key is empty or contains a non-token character.
    InvalidKey,
    /// The header contains more than 64 members.
    TooManyMembers,
    /// The encoded field value exceeds 8192 bytes.
    TooManyBytes,
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidKey => "baggage keys must be non-empty HTTP tokens",
            Self::TooManyMembers => "baggage exceeds 64 members",
            Self::TooManyBytes => "encoded baggage exceeds 8192 bytes",
        })
    }
}

impl std::error::Error for HeaderError {}

impl Baggage {
    /// Decodes a single [W3C Baggage](https://www.w3.org/TR/baggage/) field value.
    ///
    /// # Errors
    ///
    /// Returns [`HeaderError`] if the field exceeds either limit in [`Self::extract`].
    pub fn from_header(value: impl AsRef<[u8]>) -> Result<Self, HeaderError> {
        Self::extract([value])
    }

    /// Decodes repeated `baggage` field values in received order.
    ///
    /// Malformed members, including invalid escapes and properties, consume input budget but
    /// are skipped. Invalid UTF-8 in percent-encoded bytes is replaced with `U+FFFD`.
    /// The last valid occurrence of a key supplies both its value and its properties.
    ///
    /// # Errors
    ///
    /// Returns [`HeaderError`] if the combined input exceeds 64 members or 8192 bytes,
    /// counting commas between fields. No partial snapshot is returned.
    ///
    /// ```
    /// use baggage::Baggage;
    ///
    /// let bag = Baggage::extract(["region=eu,broken", "job=load%20data;batch"])?;
    /// assert_eq!(bag.get("job"), Some("load data"));
    /// assert_eq!(bag.to_header()?, "region=eu,job=load%20data;batch");
    /// # Ok::<(), baggage::HeaderError>(())
    /// ```
    pub fn extract(
        values: impl IntoIterator<Item = impl AsRef<[u8]>>,
    ) -> Result<Self, HeaderError> {
        let (baggage, _) = Self::extract_counted(values)?;
        Ok(baggage)
    }

    fn extract_counted(
        values: impl IntoIterator<Item = impl AsRef<[u8]>>,
    ) -> Result<(Self, usize), HeaderError> {
        let mut builder = Builder::new();
        let mut bytes = 0;
        let mut members = 0;
        for value in values {
            let field = value.as_ref();
            bytes += field.len() + usize::from(members != 0);
            if bytes > MAX_BYTES {
                return Err(HeaderError::TooManyBytes);
            }
            for raw in field.split(|&byte| byte == b',') {
                members += 1;
                if members > MAX_MEMBERS {
                    return Err(HeaderError::TooManyMembers);
                }
                if let Ok(raw) = str::from_utf8(raw)
                    && let Some(member) = parse_member(raw)
                {
                    builder.push(member);
                }
            }
        }
        Ok((builder.finish(), members))
    }

    /// Encodes the complete snapshot as a `baggage` field value in insertion order.
    ///
    /// An empty snapshot produces an empty string. Omit the field in that case.
    /// Values and property values are percent-encoded from UTF-8, including `=` as `%3D`.
    /// Keys pass through unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`HeaderError`] for a non-token key, more than 64 members, or an encoded value
    /// over 8192 bytes, including separators and properties. No partial field is returned.
    pub fn to_header(&self) -> Result<String, HeaderError> {
        if self.len() > MAX_MEMBERS {
            return Err(HeaderError::TooManyMembers);
        }
        let mut out = String::new();
        for i in 0..self.len() {
            write_member(&mut out, self.member_at(i))?;
        }
        Ok(out)
    }

    /// Appends missing members to existing field values, preserving their original spelling and
    /// order. Skips local keys that cannot appear in a header. Returns `None` to leave the
    /// fields untouched when there is no change, the input contains unsafe bytes, or the result
    /// cannot be encoded within the wire limits.
    ///
    /// ```
    /// use baggage::Baggage;
    ///
    /// let local = Baggage::from_iter([("region", "east"), ("file_id", "F42")]);
    /// let merged = local.merge_headers(["region=west;edge"]).unwrap();
    /// assert_eq!(merged, "region=west;edge,file_id=F42");
    /// assert_eq!(local.merge_headers([merged]), None);
    /// ```
    pub fn merge_headers(
        &self,
        values: impl IntoIterator<Item = impl AsRef<[u8]>>,
    ) -> Option<String> {
        let mut out = String::new();
        let mut multiple = false;
        for value in values {
            let field = value.as_ref();
            if field.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push(',');
                multiple = true;
            }
            if out.len() + field.len() > MAX_BYTES
                || !field.iter().all(|byte| matches!(byte, b'\t' | b' '..=b'~'))
            {
                return None;
            }
            out.push_str(str::from_utf8(field).ok()?);
        }
        let (existing, mut count) =
            Self::extract_counted((!out.is_empty()).then_some(&out)).ok()?;
        let original_len = out.len();
        for i in 0..self.len() {
            let member = self.member_at(i);
            let key = member.key.as_str();
            if !is_token(key) || existing.get(key).is_some() {
                continue;
            }
            count += 1;
            if count > MAX_MEMBERS {
                return None;
            }
            write_member(&mut out, member).ok()?;
        }
        (multiple || out.len() != original_len).then_some(out)
    }
}

fn write_member(out: &mut String, member: &Member) -> Result<(), HeaderError> {
    if !out.is_empty() {
        out.push(',');
    }
    write_pair(out, member.key.as_str(), Some(member.value.as_str()))?;
    for property in member.properties() {
        out.push(';');
        write_pair(out, &property.key, property.value.as_deref())?;
    }
    Ok(())
}

fn parse_member(raw: &str) -> Option<Member> {
    let mut parts = raw.split(';');
    let (key, value) = parts.next()?.split_once('=')?;
    let key = parse_key(key)?;
    let value = Text::from_str(&decode(value)?);
    let mut properties = Vec::new();
    for property in parts {
        properties.push(match property.split_once('=') {
            Some((key, value)) => {
                Property::new(parse_key(key)?.to_owned(), decode(value)?.into_owned())
            }
            None => Property::flag(parse_key(property)?.to_owned()),
        });
    }
    Some(Member::new(Text::from_str(key), value, properties))
}

fn parse_key(key: &str) -> Option<&str> {
    let key = key.trim_matches([' ', '\t']);
    is_token(key).then_some(key)
}

// RFC 7230 section 3.2.6. A percent sign is literal in a key.
fn is_token(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn is_literal(byte: u8) -> bool {
    byte.is_ascii_graphic() && !matches!(byte, b'"' | b',' | b';' | b'\\' | b'%')
}

fn decode(raw: &str) -> Option<Cow<'_, str>> {
    let raw = raw.trim_matches([' ', '\t']);
    if !raw.as_bytes().contains(&b'%') {
        return raw.bytes().all(is_literal).then_some(Cow::Borrowed(raw));
    }
    let mut decoded = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else if is_literal(byte) {
            decoded.push(byte);
        } else {
            return None;
        }
    }
    Some(Cow::Owned(String::from_utf8(decoded).unwrap_or_else(|e| {
        String::from_utf8_lossy(e.as_bytes()).into_owned()
    })))
}

fn write_pair(out: &mut String, key: &str, value: Option<&str>) -> Result<(), HeaderError> {
    if out.len() + key.len() + usize::from(value.is_some()) > MAX_BYTES {
        return Err(HeaderError::TooManyBytes);
    }
    if !is_token(key) {
        return Err(HeaderError::InvalidKey);
    }
    out.push_str(key);
    if let Some(value) = value {
        out.push('=');
        for byte in value.bytes() {
            if is_literal(byte) && byte != b'=' {
                out.push(char::from(byte));
            } else {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 15)]));
            }
            if out.len() > MAX_BYTES {
                return Err(HeaderError::TooManyBytes);
            }
        }
    }
    Ok(())
}
