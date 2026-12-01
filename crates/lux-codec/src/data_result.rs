//! DFU `DataResult` with partial value support and `; `-joined error accumulation.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataResult<T> {
    Ok(T),
    Partial { result: T, errors: Vec<String> },
    Err(Vec<String>),
}

impl<T> DataResult<T> {
    pub fn success(v: T) -> Self {
        Self::Ok(v)
    }

    pub fn error(msg: impl Into<String>) -> Self {
        Self::Err(vec![msg.into()])
    }

    pub fn partial(result: T, msg: impl Into<String>) -> Self {
        Self::Partial {
            result,
            errors: vec![msg.into()],
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }

    pub fn is_err(&self) -> bool {
        matches!(self, Self::Err(_))
    }

    pub fn result(self) -> Result<T, String> {
        match self {
            Self::Ok(v) => Ok(v),
            Self::Partial { errors, .. } | Self::Err(errors) => Err(errors.join("; ")),
        }
    }

    pub fn result_or_partial(self) -> Result<T, String> {
        match self {
            Self::Ok(v) | Self::Partial { result: v, .. } => Ok(v),
            Self::Err(errors) => Err(errors.join("; ")),
        }
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> DataResult<U> {
        match self {
            Self::Ok(v) => DataResult::Ok(f(v)),
            Self::Partial { result, errors } => DataResult::Partial {
                result: f(result),
                errors,
            },
            Self::Err(e) => DataResult::Err(e),
        }
    }

    pub fn flat_map<U>(self, f: impl FnOnce(T) -> DataResult<U>) -> DataResult<U> {
        match self {
            Self::Ok(v) => f(v),
            Self::Partial { result, mut errors } => match f(result) {
                DataResult::Ok(u) => DataResult::Partial { result: u, errors },
                DataResult::Partial {
                    result: u,
                    errors: mut e2,
                } => {
                    errors.append(&mut e2);
                    DataResult::Partial { result: u, errors }
                }
                DataResult::Err(mut e2) => {
                    errors.append(&mut e2);
                    DataResult::Err(errors)
                }
            },
            Self::Err(e) => DataResult::Err(e),
        }
    }

    pub fn apply2<B, R>(self, other: DataResult<B>, f: impl FnOnce(T, B) -> R) -> DataResult<R> {
        match (self, other) {
            (DataResult::Ok(a), DataResult::Ok(b)) => DataResult::Ok(f(a, b)),
            (DataResult::Ok(a), DataResult::Partial { result: b, errors }) => DataResult::Partial {
                result: f(a, b),
                errors,
            },
            (DataResult::Partial { result: a, errors }, DataResult::Ok(b)) => DataResult::Partial {
                result: f(a, b),
                errors,
            },
            (
                DataResult::Partial {
                    result: a,
                    errors: mut e1,
                },
                DataResult::Partial {
                    result: b,
                    errors: mut e2,
                },
            ) => {
                e1.append(&mut e2);
                DataResult::Partial {
                    result: f(a, b),
                    errors: e1,
                }
            }
            (a, b) => {
                let mut errs = Vec::new();
                a.collect_errors(&mut errs);
                b.collect_errors(&mut errs);
                DataResult::Err(errs)
            }
        }
    }

    pub fn promote_partial(self) -> Self {
        match self {
            Self::Partial { result, .. } => Self::Ok(result),
            other => other,
        }
    }

    pub fn errors(&self) -> &[String] {
        match self {
            Self::Ok(_) => &[],
            Self::Partial { errors, .. } | Self::Err(errors) => errors,
        }
    }

    fn collect_errors(self, out: &mut Vec<String>) {
        match self {
            Self::Ok(_) => {}
            Self::Partial { mut errors, .. } | Self::Err(mut errors) => out.append(&mut errors),
        }
    }
}

impl<T: fmt::Display> fmt::Display for DataResult<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ok(v) => write!(f, "Ok({v})"),
            Self::Partial { result, errors } => {
                write!(f, "Partial({result}, errors: {})", errors.join("; "))
            }
            Self::Err(errors) => write!(f, "Err({})", errors.join("; ")),
        }
    }
}
