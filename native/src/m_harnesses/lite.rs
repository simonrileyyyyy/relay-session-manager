// Reading only a few fields of a transcript line, without building a serde_json::Value.
//
// A Claude transcript line can be ~1 MB (a screenshot in a tool result), and the indexer only
// needs the timestamp, a few titles and the text blocks of the message. Parsing such a line into
// a Value copies every string into its own allocation; here strings the caller does not keep
// are only scanned (borrowed from the input), never copied.
//
// Exactness: a line is accepted or rejected exactly as `serde_json::from_str::<Value>` would:
// every value still goes through `deserialize_any`, so numbers are range-checked, strings are
// checked for bad escapes and lone surrogates, and nesting is limited the same way. Duplicate
// keys keep the last value, like Value's map does.
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use std::borrow::Cow;
use std::fmt;

/// Any JSON value, checked and thrown away.
pub struct Skip;
impl<'de> Deserialize<'de> for Skip {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(SkipV)
    }
}
struct SkipV;
impl<'de> Visitor<'de> for SkipV {
    type Value = Skip;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Skip, E> {
        Ok(Skip)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Skip, E> {
        Ok(Skip)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Skip, E> {
        Ok(Skip)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Skip, E> {
        Ok(Skip)
    }
    fn visit_str<E>(self, _: &str) -> Result<Skip, E> {
        Ok(Skip)
    }
    fn visit_unit<E>(self) -> Result<Skip, E> {
        Ok(Skip)
    }
    fn visit_none<E>(self) -> Result<Skip, E> {
        Ok(Skip)
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Skip, D::Error> {
        Skip::deserialize(d)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Skip, A::Error> {
        while a.next_element::<Skip>()?.is_some() {}
        Ok(Skip)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Skip, A::Error> {
        while a.next_key::<Key>()?.is_some() {
            a.next_value::<Skip>()?;
        }
        Ok(Skip)
    }
}

/// An object key (borrowed when it has no escapes).
pub struct Key<'a>(pub Cow<'a, str>);
impl<'de> Deserialize<'de> for Key<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(KeyV)
    }
}
struct KeyV;
impl<'de> Visitor<'de> for KeyV {
    type Value = Key<'de>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a key")
    }
    fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Key<'de>, E> {
        Ok(Key(Cow::Borrowed(v)))
    }
    fn visit_str<E>(self, v: &str) -> Result<Key<'de>, E> {
        Ok(Key(Cow::Owned(v.to_string())))
    }
    fn visit_string<E>(self, v: String) -> Result<Key<'de>, E> {
        Ok(Key(Cow::Owned(v)))
    }
}

/// A value kept only when it is a string; anything else is checked and dropped.
pub enum Str<'a> {
    S(Cow<'a, str>),
    Other,
}
impl<'a> Str<'a> {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Str::S(s) => Some(s),
            Str::Other => None,
        }
    }
}
impl<'de> Deserialize<'de> for Str<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrV)
    }
}
struct StrV;
impl<'de> Visitor<'de> for StrV {
    type Value = Str<'de>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Str<'de>, E> {
        Ok(Str::S(Cow::Borrowed(v)))
    }
    fn visit_str<E>(self, v: &str) -> Result<Str<'de>, E> {
        Ok(Str::S(Cow::Owned(v.to_string())))
    }
    fn visit_string<E>(self, v: String) -> Result<Str<'de>, E> {
        Ok(Str::S(Cow::Owned(v)))
    }
    fn visit_bool<E>(self, _: bool) -> Result<Str<'de>, E> {
        Ok(Str::Other)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Str<'de>, E> {
        Ok(Str::Other)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Str<'de>, E> {
        Ok(Str::Other)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Str<'de>, E> {
        Ok(Str::Other)
    }
    fn visit_unit<E>(self) -> Result<Str<'de>, E> {
        Ok(Str::Other)
    }
    fn visit_none<E>(self) -> Result<Str<'de>, E> {
        Ok(Str::Other)
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Str<'de>, D::Error> {
        Str::deserialize(d)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, a: A) -> Result<Str<'de>, A::Error> {
        SkipV.visit_seq(a).map(|_| Str::Other)
    }
    fn visit_map<A: MapAccess<'de>>(self, a: A) -> Result<Str<'de>, A::Error> {
        SkipV.visit_map(a).map(|_| Str::Other)
    }
}

/// Decode any JSON value: objects go to `on_map`, everything else gives `other`.
macro_rules! object_or_other {
    ($name:ident, $out:ty, $other:expr, |$a:ident| $on_map:block) => {
        struct $name;
        impl<'de> Visitor<'de> for $name {
            type Value = $out;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_bool<E>(self, _: bool) -> Result<$out, E> {
                Ok($other)
            }
            fn visit_i64<E>(self, _: i64) -> Result<$out, E> {
                Ok($other)
            }
            fn visit_u64<E>(self, _: u64) -> Result<$out, E> {
                Ok($other)
            }
            fn visit_f64<E>(self, _: f64) -> Result<$out, E> {
                Ok($other)
            }
            fn visit_str<E>(self, _: &str) -> Result<$out, E> {
                Ok($other)
            }
            fn visit_unit<E>(self) -> Result<$out, E> {
                Ok($other)
            }
            fn visit_none<E>(self) -> Result<$out, E> {
                Ok($other)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, a: A) -> Result<$out, A::Error> {
                SkipV.visit_seq(a).map(|_| $other)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut $a: A) -> Result<$out, A::Error> $on_map
        }
    };
}

/// A content block: `{ type, text }`. Counts when type is "text" and text is a string.
struct Block<'a>(Option<Cow<'a, str>>);
impl<'de> Deserialize<'de> for Block<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(BlockV)
    }
}
object_or_other!(BlockV, Block<'de>, Block(None), |a| {
    let mut ty: Option<Str<'de>> = None;
    let mut text: Option<Str<'de>> = None;
    while let Some(k) = a.next_key::<Key>()? {
        match &*k.0 {
            "type" => ty = Some(a.next_value()?),
            "text" => text = Some(a.next_value()?),
            _ => {
                a.next_value::<Skip>()?;
            }
        }
    }
    let is_text = matches!(&ty, Some(Str::S(t)) if t == "text");
    Ok(Block(match (is_text, text) {
        (true, Some(Str::S(t))) => Some(t),
        _ => None,
    }))
});

/// `message.content`: a string, the text blocks of an array, or neither.
pub enum Content<'a> {
    Str(Cow<'a, str>),
    Texts(Vec<Cow<'a, str>>),
    Other,
}
impl<'de> Deserialize<'de> for Content<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(ContentV)
    }
}
struct ContentV;
impl<'de> Visitor<'de> for ContentV {
    type Value = Content<'de>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Content<'de>, E> {
        Ok(Content::Str(Cow::Borrowed(v)))
    }
    fn visit_str<E>(self, v: &str) -> Result<Content<'de>, E> {
        Ok(Content::Str(Cow::Owned(v.to_string())))
    }
    fn visit_string<E>(self, v: String) -> Result<Content<'de>, E> {
        Ok(Content::Str(Cow::Owned(v)))
    }
    fn visit_bool<E>(self, _: bool) -> Result<Content<'de>, E> {
        Ok(Content::Other)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Content<'de>, E> {
        Ok(Content::Other)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Content<'de>, E> {
        Ok(Content::Other)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Content<'de>, E> {
        Ok(Content::Other)
    }
    fn visit_unit<E>(self) -> Result<Content<'de>, E> {
        Ok(Content::Other)
    }
    fn visit_none<E>(self) -> Result<Content<'de>, E> {
        Ok(Content::Other)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Content<'de>, A::Error> {
        let mut texts = vec![];
        while let Some(b) = a.next_element::<Block>()? {
            if let Some(t) = b.0 {
                texts.push(t);
            }
        }
        Ok(Content::Texts(texts))
    }
    fn visit_map<A: MapAccess<'de>>(self, a: A) -> Result<Content<'de>, A::Error> {
        SkipV.visit_map(a).map(|_| Content::Other)
    }
}

/// `message`: a string, an object (its `content`), or neither.
pub enum Message<'a> {
    Str(Cow<'a, str>),
    Obj(Option<Content<'a>>),
    Other,
}
impl<'de> Deserialize<'de> for Message<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(MessageV)
    }
}
struct MessageV;
impl<'de> Visitor<'de> for MessageV {
    type Value = Message<'de>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Message<'de>, E> {
        Ok(Message::Str(Cow::Borrowed(v)))
    }
    fn visit_str<E>(self, v: &str) -> Result<Message<'de>, E> {
        Ok(Message::Str(Cow::Owned(v.to_string())))
    }
    fn visit_string<E>(self, v: String) -> Result<Message<'de>, E> {
        Ok(Message::Str(Cow::Owned(v)))
    }
    fn visit_bool<E>(self, _: bool) -> Result<Message<'de>, E> {
        Ok(Message::Other)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Message<'de>, E> {
        Ok(Message::Other)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Message<'de>, E> {
        Ok(Message::Other)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Message<'de>, E> {
        Ok(Message::Other)
    }
    fn visit_unit<E>(self) -> Result<Message<'de>, E> {
        Ok(Message::Other)
    }
    fn visit_none<E>(self) -> Result<Message<'de>, E> {
        Ok(Message::Other)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, a: A) -> Result<Message<'de>, A::Error> {
        SkipV.visit_seq(a).map(|_| Message::Other)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Message<'de>, A::Error> {
        let mut content = None;
        while let Some(k) = a.next_key::<Key>()? {
            if k.0 == "content" {
                content = Some(a.next_value()?);
            } else {
                a.next_value::<Skip>()?;
            }
        }
        Ok(Message::Obj(content))
    }
}

/// The fields of a Claude transcript line the indexer reads (claude.js parseLine).
#[derive(Default)]
pub struct ClaudeLine<'a> {
    pub timestamp: Option<Str<'a>>,
    pub slug: Option<Str<'a>>,
    pub ty: Option<Str<'a>>,
    pub custom_title: Option<Str<'a>>,
    pub ai_title: Option<Str<'a>>,
    pub role: Option<Str<'a>>,
    pub message: Option<Message<'a>>,
}
impl<'de> Deserialize<'de> for ClaudeLine<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(ClaudeLineV)
    }
}
object_or_other!(ClaudeLineV, ClaudeLine<'de>, ClaudeLine::default(), |a| {
    let mut l = ClaudeLine::default();
    while let Some(k) = a.next_key::<Key>()? {
        match &*k.0 {
            "timestamp" => l.timestamp = Some(a.next_value()?),
            "slug" => l.slug = Some(a.next_value()?),
            "type" => l.ty = Some(a.next_value()?),
            "customTitle" => l.custom_title = Some(a.next_value()?),
            "aiTitle" => l.ai_title = Some(a.next_value()?),
            "role" => l.role = Some(a.next_value()?),
            "message" => l.message = Some(a.next_value()?),
            _ => {
                a.next_value::<Skip>()?;
            }
        }
    }
    Ok(l)
});

/// A field as a non-empty string (tstr).
pub fn tstr<'b>(v: &'b Option<Str<'_>>) -> Option<&'b str> {
    v.as_ref().and_then(|s| s.as_str()).filter(|s| !s.is_empty())
}
/// A field as a string (as_str).
pub fn sstr<'b>(v: &'b Option<Str<'_>>) -> Option<&'b str> {
    v.as_ref().and_then(|s| s.as_str())
}

/// Parse a line, accepting and rejecting exactly what `serde_json::from_str::<Value>` does.
pub fn parse_claude_line(line: &str) -> Option<ClaudeLine<'_>> {
    // (serde's IgnoredAny is not used: serde_json skips numbers in it without range checks)
    serde_json::from_str(line).ok()
}
