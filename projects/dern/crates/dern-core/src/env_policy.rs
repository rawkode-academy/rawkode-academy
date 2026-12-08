//! Policy for environment variables exported by vaults and machine bundles.
//!
//! Only plain ASCII identifiers are allowed as variable names, and names that
//! alter how shells, linkers, compilers, language runtimes, TLS stacks,
//! proxies or developer CLIs find and execute code are forbidden.

use std::collections::BTreeMap;

use crate::{Error, Result};

/// Exact variable names (upper-cased) that a vault or bundle may not set.
const FORBIDDEN_EXACT: &[&str] = &[
    // Shells and terminal startup.
    "BASH_ENV",
    "ENV",
    "BASHOPTS",
    "SHELLOPTS",
    "PROMPT_COMMAND",
    "PS0",
    "PS1",
    "PS2",
    "PS3",
    "PS4",
    "IFS",
    "CDPATH",
    "GLOBIGNORE",
    "ZDOTDIR",
    "SHELL",
    "HOME",
    "FPATH",
    "SHINIT",
    "INPUTRC",
    "HISTFILE",
    "FCEDIT",
    "FIGNORE",
    "EXECIGNORE",
    // Dynamic linkers, loaders, locale and DNS resolver overrides.
    "PATH",
    "MANPATH",
    "INFOPATH",
    "GCONV_PATH",
    "LOCPATH",
    "NLSPATH",
    "GLIBC_TUNABLES",
    "HOSTALIASES",
    "HOST_ALIASES",
    "LOCALDOMAIN",
    "RES_OPTIONS",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TZDIR",
    "TERMINFO",
    "TERMINFO_DIRS",
    "TERMCAP",
    "LIBPATH",
    "SHLIB_PATH",
    // Editors, pagers and browsers.
    "EDITOR",
    "VISUAL",
    "PAGER",
    "MANPAGER",
    "BROWSER",
    "LESSOPEN",
    "LESSCLOSE",
    "LESSKEY",
    "LESSKEYIN",
    "VIMINIT",
    "EXINIT",
    "MYVIMRC",
    "GVIMINIT",
    // OpenSSL, TLS trust stores and proxies.
    "OPENSSL_CONF",
    "OPENSSL_CONF_INCLUDE",
    "OPENSSL_ENGINES",
    "OPENSSL_MODULES",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "SSLKEYLOGFILE",
    "CURL_CA_BUNDLE",
    "CURL_HOME",
    "REQUESTS_CA_BUNDLE",
    "HTTPLIB2_CA_CERTS",
    "GRPC_DEFAULT_SSL_ROOTS_FILE_PATH",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "FTP_PROXY",
    "NO_PROXY",
    "SOCKS_PROXY",
    // Compilers, linkers and build toolchains.
    "CC",
    "CXX",
    "CPP",
    "AS",
    "AR",
    "LD",
    "NM",
    "OBJCOPY",
    "OBJDUMP",
    "RANLIB",
    "STRIP",
    "CFLAGS",
    "CXXFLAGS",
    "CPPFLAGS",
    "LDFLAGS",
    "FFLAGS",
    "FCFLAGS",
    "ASFLAGS",
    "ARFLAGS",
    "MAKEFLAGS",
    "MFLAGS",
    "GNUMAKEFLAGS",
    "PKG_CONFIG",
    "PKG_CONFIG_PATH",
    "PKG_CONFIG_LIBDIR",
    "PKG_CONFIG_SYSROOT_DIR",
    "LIBTOOL",
    "M4",
    // Go, Rust and JVM/PHP/R build & runtime variables.
    "GOENV",
    "GOPATH",
    "GOBIN",
    "GOMODCACHE",
    "GOCACHE",
    "GOFLAGS",
    "GOROOT",
    "GOTOOLCHAIN",
    "GOPROXY",
    "GOSUMDB",
    "GONOSUMDB",
    "GOINSECURE",
    "GOPRIVATE",
    "GOOS",
    "GOARCH",
    "GODEBUG",
    "RUSTC",
    "RUSTDOC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CLASSPATH",
    "JDK_JAVA_OPTIONS",
    "_JAVA_OPTIONS",
    "MAVEN_OPTS",
    "GRADLE_OPTS",
    "SBT_OPTS",
    "ANT_OPTS",
    "PHPRC",
    "PHP_INI_SCAN_DIR",
    "R_ENVIRON",
    "R_PROFILE",
    "R_LIBS",
    "JULIA_LOAD_PATH",
    "ERL_FLAGS",
    "ELIXIR_ERL_OPTIONS",
    "HEX_HOME",
    "STACK_ROOT",
    // Cloud, container, Kubernetes and VCS tool configuration files.
    "KUBECONFIG",
    "AWS_CONFIG_FILE",
    "AWS_SHARED_CREDENTIALS_FILE",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    "AWS_CA_BUNDLE",
    "AWS_PROFILE",
    "AWS_SDK_LOAD_CONFIG",
    "DOCKER_CONFIG",
    "DOCKER_HOST",
    "DOCKER_CERT_PATH",
    "DOCKER_TLS_VERIFY",
    "DOCKER_CONTEXT",
    "HELM_PLUGINS",
    "HELM_DATA_HOME",
    "HELM_CONFIG_HOME",
    "HELM_CACHE_HOME",
    "HELM_DRIVER",
    "GH_CONFIG_DIR",
    "GH_HOST",
    "GLAB_CONFIG_DIR",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "CLOUDSDK_CONFIG",
    "AZURE_CONFIG_DIR",
    "RSYNC_RSH",
    "CVS_RSH",
    "SVN_SSH",
    "P4PORT",
    "P4CONFIG",
    // Windows command/path/shell resolution variables.
    "COMSPEC",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "SYSTEMDRIVE",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "COMMONPROGRAMFILES",
    "PSMODULEPATH",
    "WSLENV",
    "HOMEDRIVE",
    "HOMEPATH",
    "CMDLINE",
];

/// Variable prefixes (upper-cased) that a vault or bundle may not set.
const FORBIDDEN_PREFIXES: &[&str] = &[
    "DERN_",
    "LD_",
    "DYLD_",
    "BASH_",
    "ZSH_",
    "GIT_",
    "SSH_",
    "XDG_",
    "MALLOC_",
    "NSS_",
    "OPENSSL_",
    "CGO_",
    "CMAKE_",
    "KUBECTL_",
    "PYTHON",
    "PIP_",
    "PIPENV_",
    "POETRY_",
    "UV_",
    "CONDA_",
    "PERL",
    "RUBY",
    "GEM_",
    "BUNDLE_",
    "IRB_",
    "LUA_",
    "JAVA_",
    "DOTNET_",
    "CORECLR_",
    "COR_",
    "COMPLUS_",
    "PHP_",
    "NPM_",
    "BUN_",
    "NODE_",
    "DENO_",
    "CARGO_",
    "POWERSHELL_",
    "RLD_",
    "_RLD_",
    "NIX_",
    "GUIX_",
];

/// Standard auth tokens whose names fall under a blocked prefix but carry
/// credentials rather than loader or config paths.
const ALLOWED_TOKEN_EXCEPTIONS: &[&str] = &[
    "CARGO_REGISTRY_TOKEN",
    "NODE_AUTH_TOKEN",
    "NPM_TOKEN",
    "UV_PUBLISH_TOKEN",
];

/// Whether `name` is a valid POSIX/portable identifier (`[A-Za-z_][A-Za-z0-9_]*`).
fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `name` is a Dern configuration variable (`DERN_*`, case-insensitive).
#[must_use]
pub fn is_dern_var(name: &str) -> bool {
    name.to_ascii_uppercase().starts_with("DERN_")
}

/// Whether a vault or machine bundle is forbidden from setting `name`.
#[must_use]
pub fn is_forbidden(name: &str) -> bool {
    if !is_identifier(name) {
        return true;
    }
    let upper = name.to_ascii_uppercase();
    if ALLOWED_TOKEN_EXCEPTIONS.contains(&upper.as_str()) {
        return false;
    }
    FORBIDDEN_EXACT.contains(&upper.as_str())
        || FORBIDDEN_PREFIXES.iter().any(|p| upper.starts_with(p))
}

/// Checks that `name` is permitted by the environment policy.
pub fn validate_name(name: &str) -> Result<()> {
    if is_forbidden(name) {
        return Err(Error::NotAuthorized(format!(
            "forbidden environment variable name {name:?}"
        )));
    }
    Ok(())
}

/// Checks that `value` for `name` contains no NUL bytes.
pub fn validate_value(name: &str, value: &str) -> Result<()> {
    if value.contains('\0') {
        return Err(Error::Malformed {
            what: "environment variable",
            detail: format!("value for {name:?} contains NUL byte"),
        });
    }
    Ok(())
}

/// Validates every variable name and value in `env`.
pub fn validate_env(env: &BTreeMap<String, String>) -> Result<()> {
    for (k, v) in env {
        validate_name(k)?;
        validate_value(k, v)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbids_malformed_and_dangerous_names() {
        for bad in [
            "",
            "A=B",
            "A\0B",
            "1ABC",
            "WITH SPACE",
            "LD_PRELOAD",
            "ld_library_path",
            "DYLD_INSERT_LIBRARIES",
            "DERN_PASSPHRASE",
            "BASH_ENV",
            "FPATH",
            "SHINIT",
            "OPENSSL_CONF",
            "OPENSSL_ENGINES",
            "OPENSSL_MODULES",
            "openssl_conf",
            "GOENV",
            "GOPATH",
            "KUBECONFIG",
            "AWS_CONFIG_FILE",
            "DOCKER_CONFIG",
            "CC",
            "CXX",
            "CFLAGS",
            "LDFLAGS",
            "CARGO_HOME",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_BUILD_RUSTC",
            "PIP_INDEX_URL",
            "PIP_CONFIG_FILE",
            "NPM_CONFIG_USERCONFIG",
            "BUN_INSTALL",
            "NODE_OPTIONS",
            "NODE_PATH",
            "NODE_TLS_REJECT_UNAUTHORIZED",
            "COMSPEC",
            "PATHEXT",
            "SYSTEMROOT",
            "WINDIR",
            "PSMODULEPATH",
            "GIT_CONFIG_COUNT",
            "SSH_ASKPASS",
            "PYTHONHOME",
            "PYTHONPATH",
            "HTTPS_PROXY",
        ] {
            assert!(is_forbidden(bad), "{bad} should be forbidden");
        }
        for ok in [
            "DATABASE_URL",
            "AWS_SECRET_ACCESS_KEY",
            "PATHLIKE",
            "GITHUB_TOKEN",
            "NPM_TOKEN",
            "NODE_AUTH_TOKEN",
            "CARGO_REGISTRY_TOKEN",
            "UV_PUBLISH_TOKEN",
            "_PRIVATE",
        ] {
            assert!(!is_forbidden(ok), "{ok} should be allowed");
        }
    }

    #[test]
    fn rejects_nul_values() {
        let env = BTreeMap::from([("API_KEY".into(), "abc\0def".into())]);
        assert!(validate_env(&env).is_err());
    }
}
