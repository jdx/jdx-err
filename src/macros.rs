//! Ergonomic error construction macros.

/// Constructs an ad-hoc [`crate::Report`] using `format!` syntax.
///
/// # Examples
///
/// ```
/// use jdx_err::err;
///
/// let tool = "node";
/// let report = err!("failed to install {tool}");
/// assert_eq!(report.to_string(), "failed to install node");
/// ```
#[macro_export]
macro_rules! err {
    ($($arg:tt)*) => {
        $crate::Report::msg(::std::format!($($arg)*))
    };
}

/// Returns early from a function with an ad-hoc [`crate::Report`].
///
/// # Examples
///
/// ```
/// use jdx_err::{Result, bail};
///
/// fn check(ok: bool) -> Result<()> {
///     if !ok {
///         bail!("something went wrong");
///     }
///     Ok(())
/// }
/// assert!(check(false).is_err());
/// ```
#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => {
        return ::std::result::Result::Err($crate::err!($($arg)*))
    };
}

/// Returns early with a silent exit request ([`crate::Report::exit`]) and zero backtrace cost.
///
/// # Examples
///
/// ```
/// use jdx_err::{Result, bail_exit};
///
/// fn check() -> Result<()> {
///     bail_exit!(2);
/// }
/// assert_eq!(check().unwrap_err().requested_exit_code(), Some(2));
/// ```
#[macro_export]
macro_rules! bail_exit {
    ($code:expr) => {
        return ::std::result::Result::Err($crate::Report::exit($code))
    };
}

/// Returns early with an error if `$cond` evaluates to `false`.
///
/// # Examples
///
/// ```
/// use jdx_err::{Result, ensure};
///
/// fn require_positive(n: i32) -> Result<()> {
///     ensure!(n > 0, "expected positive number, got {n}");
///     Ok(())
/// }
/// assert!(require_positive(-1).is_err());
/// ```
#[macro_export]
macro_rules! ensure {
    ($cond:expr $(,)?) => {
        if !$cond {
            $crate::bail!("condition failed: `{}`", ::std::stringify!($cond));
        }
    };
    ($cond:expr, $($arg:tt)+) => {
        if !$cond {
            $crate::bail!($($arg)+);
        }
    };
}
