//! Where a catalog is installed. Weblate names the Chinese catalogs by script (`zh_Hans`), while
//! gettext looks under the region names GTK, libadwaita and the system use (`zh_CN`), so a
//! catalog is installed, and the process language is set, under that name. Catalog names stay
//! the language's id everywhere else. Shared with the build script and xtask; CMake keeps the
//! same table.

const INSTALLED_NAMES: &[(&str, &str)] = &[("zh_Hans", "zh_CN"), ("zh_Hant", "zh_TW")];

/// The locale name gettext finds `catalog` under.
pub fn installed_name(catalog: &str) -> &str {
    INSTALLED_NAMES
        .iter()
        .find_map(|(name, installed)| (*name == catalog).then_some(*installed))
        .unwrap_or(catalog)
}

/// The catalog installed under `installed`.
#[allow(dead_code)] // The build script and xtask only install.
pub fn catalog_name(installed: &str) -> &str {
    INSTALLED_NAMES
        .iter()
        .find_map(|(name, locale)| (*locale == installed).then_some(*name))
        .unwrap_or(installed)
}
