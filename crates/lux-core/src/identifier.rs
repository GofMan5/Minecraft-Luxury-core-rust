//! port: net.minecraft.resources.Identifier @26.3 h=ebcae1ad

use std::cmp::Ordering;
use std::fmt;

use lux_jcompat::{JavaHash, string};

pub const DEFAULT_NAMESPACE: &str = "minecraft";

/// `namespace:path` resource identifier.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Identifier {
    namespace: String,
    path: String,
}

/// `IdentifierException`.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
#[error("{0}")]
pub struct IdentifierError(pub String);

impl Identifier {
    fn new_unchecked(namespace: &str, path: &str) -> Self {
        Self {
            namespace: namespace.to_owned(),
            path: path.to_owned(),
        }
    }

    // port: net.minecraft.resources.Identifier#createUntrusted h=26acd7e9
    fn create_untrusted(namespace: &str, path: &str) -> Result<Self, IdentifierError> {
        assert_valid_namespace(namespace, path)?;
        assert_valid_path(namespace, path)?;
        Ok(Self::new_unchecked(namespace, path))
    }

    // port: net.minecraft.resources.Identifier#fromNamespaceAndPath h=dd4c0797
    pub fn from_namespace_and_path(namespace: &str, path: &str) -> Result<Self, IdentifierError> {
        Self::create_untrusted(namespace, path)
    }

    // port: net.minecraft.resources.Identifier#parse h=30cc02a6
    pub fn parse(identifier: &str) -> Result<Self, IdentifierError> {
        Self::by_separator(identifier, ':')
    }

    // port: net.minecraft.resources.Identifier#withDefaultNamespace h=4b0ba7e9
    pub fn with_default_namespace(path: &str) -> Result<Self, IdentifierError> {
        assert_valid_path(DEFAULT_NAMESPACE, path)?;
        Ok(Self::new_unchecked(DEFAULT_NAMESPACE, path))
    }

    /// Infallible `withDefaultNamespace` for compile-time-known vanilla paths.
    pub fn vanilla(path: &str) -> Self {
        Self::with_default_namespace(path).expect("invalid vanilla path")
    }

    // port: net.minecraft.resources.Identifier#tryParse h=ef356ad8
    pub fn try_parse(identifier: &str) -> Option<Self> {
        Self::try_by_separator(identifier, ':')
    }

    // port: net.minecraft.resources.Identifier#tryBuild h=c53e9021
    pub fn try_build(namespace: &str, path: &str) -> Option<Self> {
        (is_valid_namespace(namespace) && is_valid_path(path))
            .then(|| Self::new_unchecked(namespace, path))
    }

    // port: net.minecraft.resources.Identifier#bySeparator h=5ca80b80
    pub fn by_separator(identifier: &str, separator: char) -> Result<Self, IdentifierError> {
        match identifier.find(separator) {
            Some(i) => {
                let path = &identifier[i + separator.len_utf8()..];
                if i != 0 {
                    Self::create_untrusted(&identifier[..i], path)
                } else {
                    Self::with_default_namespace(path)
                }
            }
            None => Self::with_default_namespace(identifier),
        }
    }

    // port: net.minecraft.resources.Identifier#tryBySeparator h=cd6eb22b
    pub fn try_by_separator(identifier: &str, separator: char) -> Option<Self> {
        match identifier.find(separator) {
            Some(i) => {
                let path = &identifier[i + separator.len_utf8()..];
                if !is_valid_path(path) {
                    None
                } else if i != 0 {
                    let namespace = &identifier[..i];
                    is_valid_namespace(namespace).then(|| Self::new_unchecked(namespace, path))
                } else {
                    Some(Self::new_unchecked(DEFAULT_NAMESPACE, path))
                }
            }
            None => is_valid_path(identifier)
                .then(|| Self::new_unchecked(DEFAULT_NAMESPACE, identifier)),
        }
    }

    /// The string codec's decode: `Err` carries the `DataResult` error message.
    // port: net.minecraft.resources.Identifier#read(String) h=99348017
    pub fn read(input: &str) -> Result<Self, String> {
        Self::parse(input).map_err(|e| format!("Not a valid resource location: {input} {}", e.0))
    }

    // port: net.minecraft.resources.Identifier#getPath h=61b60042
    pub fn path(&self) -> &str {
        &self.path
    }

    // port: net.minecraft.resources.Identifier#getNamespace h=9faae336
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    // port: net.minecraft.resources.Identifier#withPath(String) h=bbe7976b
    pub fn with_path(&self, new_path: &str) -> Result<Self, IdentifierError> {
        assert_valid_path(&self.namespace, new_path)?;
        Ok(Self::new_unchecked(&self.namespace, new_path))
    }

    // port: net.minecraft.resources.Identifier#withPrefix h=312c3f01
    pub fn with_prefix(&self, prefix: &str) -> Result<Self, IdentifierError> {
        self.with_path(&format!("{prefix}{}", self.path))
    }

    // port: net.minecraft.resources.Identifier#withSuffix h=6496c7ee
    pub fn with_suffix(&self, suffix: &str) -> Result<Self, IdentifierError> {
        self.with_path(&format!("{}{suffix}", self.path))
    }

    // port: net.minecraft.resources.Identifier#toDebugFileName h=871b753b
    pub fn to_debug_file_name(&self) -> String {
        self.to_string().replace(['/', ':'], "_")
    }

    // port: net.minecraft.resources.Identifier#toLanguageKey() h=b2cc0975
    pub fn to_language_key(&self) -> String {
        format!("{}.{}", self.namespace, self.path)
    }

    // port: net.minecraft.resources.Identifier#toShortLanguageKey h=d2b26d3b
    pub fn to_short_language_key(&self) -> String {
        if self.namespace == DEFAULT_NAMESPACE {
            self.path.clone()
        } else {
            self.to_language_key()
        }
    }

    // port: net.minecraft.resources.Identifier#toShortString h=9f3134be
    pub fn to_short_string(&self) -> String {
        if self.namespace == DEFAULT_NAMESPACE {
            self.path.clone()
        } else {
            self.to_string()
        }
    }

    // port: net.minecraft.resources.Identifier#toLanguageKey(String) h=1d800820
    pub fn to_language_key_prefixed(&self, prefix: &str) -> String {
        format!("{prefix}.{}", self.to_language_key())
    }

    // port: net.minecraft.resources.Identifier#toLanguageKey(String,String) h=86c56a17
    pub fn to_language_key_affixed(&self, prefix: &str, suffix: &str) -> String {
        format!("{prefix}.{}.{suffix}", self.to_language_key())
    }
}

impl fmt::Display for Identifier {
    // port: net.minecraft.resources.Identifier#toString h=77db3f04
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.namespace, self.path)
    }
}

impl JavaHash for Identifier {
    // port: net.minecraft.resources.Identifier#hashCode h=3da7a21f
    fn java_hash(&self) -> i32 {
        string::hash_code(&self.namespace)
            .wrapping_mul(31)
            .wrapping_add(string::hash_code(&self.path))
    }

    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Identifier {
    // port: net.minecraft.resources.Identifier#compareTo h=a3ffd561
    fn cmp(&self, o: &Self) -> Ordering {
        string::compare_to(&self.path, &o.path)
            .then_with(|| string::compare_to(&self.namespace, &o.namespace))
    }
}

impl PartialOrd for Identifier {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

// port: net.minecraft.resources.Identifier#isAllowedInIdentifier h=cee28fa4
pub fn is_allowed_in_identifier(c: char) -> bool {
    matches!(c, '0'..='9' | 'a'..='z' | '_' | ':' | '/' | '.' | '-')
}

// port: net.minecraft.resources.Identifier#isValidPath h=cac32930
pub fn is_valid_path(path: &str) -> bool {
    path.chars().all(valid_path_char)
}

// port: net.minecraft.resources.Identifier#isValidNamespace h=a0eb6ffd
pub fn is_valid_namespace(namespace: &str) -> bool {
    namespace != ".." && namespace.chars().all(valid_namespace_char)
}

// port: net.minecraft.resources.Identifier#assertValidNamespace h=91e271db
fn assert_valid_namespace(namespace: &str, path: &str) -> Result<(), IdentifierError> {
    if is_valid_namespace(namespace) {
        Ok(())
    } else {
        Err(IdentifierError(format!(
            "Non [a-z0-9_.-] character in namespace of identifier: {namespace}:{path}"
        )))
    }
}

// port: net.minecraft.resources.Identifier#validPathChar h=add8cc5d
pub fn valid_path_char(c: char) -> bool {
    matches!(c, '_' | '-' | 'a'..='z' | '0'..='9' | '/' | '.')
}

// port: net.minecraft.resources.Identifier#validNamespaceChar h=40495176
fn valid_namespace_char(c: char) -> bool {
    matches!(c, '_' | '-' | 'a'..='z' | '0'..='9' | '.')
}

// port: net.minecraft.resources.Identifier#assertValidPath h=7095e4c7
fn assert_valid_path(namespace: &str, path: &str) -> Result<(), IdentifierError> {
    if is_valid_path(path) {
        Ok(())
    } else {
        Err(IdentifierError(format!(
            "Non [a-z0-9/._-] character in path of location: {namespace}:{path}"
        )))
    }
}
