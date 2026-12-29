//! Ergonomic error construction macros.

/// Constructs a [`crate::Report`] from a format string, any `std::error::Error`,
/// any `Display` value, or an existing [`crate::Report`].
///
/// # Examples
///
/// ```
/// use jdx_err::err;
///
/// let tool = "node";
/// let report = err!("failed to install {tool}");
/// assert_eq!(report.to_string(), "failed to install node");
///
/// let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");
/// let wrapped = err!(io_err);
/// assert!(wrapped.is::<std::io::Error>());
/// ```
#[macro_export]
macro_rules! err {
    ($msg:literal $(,)?) => {
        $crate::Report::msg(::std::format!($msg))
    };
    ($err:expr $(,)?) => {{
        use $crate::__private::{IntoAdhocKind as _, IntoErrorKind as _, IntoReportKind as _};
        let __jdx_err_val = $err;
        (&&$crate::__private::kind_wrap(&__jdx_err_val))
            .jdx_err_kind()
            .make(__jdx_err_val)
    }};
    ($fmt:expr, $($arg:tt)*) => {
        $crate::Report::msg(::std::format!($fmt, $($arg)*))
    };
}

/// Returns early from a function with a [`crate::Report`].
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
