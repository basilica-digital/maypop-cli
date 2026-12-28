use super::*;

/// Create `maypop.toml` without replacing existing project configuration.
pub(crate) fn create_config(repository: &Path, app: Option<&AppConfig>) -> Result<PathBuf> {
    let path = repository.join(CONFIG_FILE);
    if path.exists() {
        load_config(repository)?;
        let mut document = read_document(&path)?;
        if document.get("app").is_none() {
            if let Some(app) = app {
                document["app"] = Item::Table(app_table(app));
                std::fs::write(&path, document.to_string())
                    .with_context(|| format!("could not update {}", path.display()))?;
            }
        } else {
            parse_app_config(&document)?;
        }
        return Ok(path);
    }
    let framework = detect_framework(repository)?.unwrap_or(Framework::Auto);
    let mut document = DocumentMut::new();
    if let Some(app) = app {
        document["app"] = Item::Table(app_table(app));
    }
    let mut build = Table::new();
    build["framework"] = value(framework.to_string());
    document["build"] = Item::Table(build);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("could not create {}", path.display()))?;
    file.write_all(document.to_string().as_bytes())?;
    Ok(path)
}

/// Uses `.maypop/.gitignore`, so the repository's own `.gitignore` stays as it is.
pub(crate) fn ignore_maypop_local(repository: &Path) -> Result<()> {
    let directory = repository.join(".maypop");
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    let path = directory.join(".gitignore");
    let existing = match std::fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(error).with_context(|| format!("could not read {}", path.display()));
        }
    };
    let present: Vec<&str> = existing.lines().map(str::trim).collect();
    let missing: Vec<&str> = MAYPOP_LOCAL_PATTERNS
        .iter()
        .copied()
        // An unanchored entry already covers the top-level path.
        .filter(|pattern| !present.contains(pattern) && !present.contains(&&pattern[1..]))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let mut contents = existing;
    if !contents.is_empty() && !contents.ends_with('\n') {
        contents.push('\n');
    }
    if contents.is_empty() {
        contents.push_str("# Maypop SDK files for this machine\n");
    }
    for pattern in missing {
        contents.push_str(pattern);
        contents.push('\n');
    }
    std::fs::write(&path, contents).with_context(|| format!("could not update {}", path.display()))
}

pub(crate) fn app_config(repository: &Path) -> Result<Option<AppConfig>> {
    let path = repository.join(CONFIG_FILE);
    let document = read_document(&path)?;
    parse_app_config(&document)
}

/// Read app metadata when the repository already has a `maypop.toml`.
pub(crate) fn existing_app_config(repository: &Path) -> Result<Option<AppConfig>> {
    let path = repository.join(CONFIG_FILE);
    if !path.exists() {
        return Ok(None);
    }
    app_config(repository)
}

pub(super) fn read_document(path: &Path) -> Result<DocumentMut> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}; run `maypop init`", path.display()))?;
    let document = raw
        .parse::<DocumentMut>()
        .with_context(|| format!("invalid {}", path.display()))?;
    maypop_product_manifest::parse(&document)
        .map_err(|error| anyhow::anyhow!("invalid {}: {error}", path.display()))?;
    Ok(document)
}

fn app_table(app: &AppConfig) -> Table {
    let mut table = Table::new();
    if let Some(name) = &app.name {
        table["name"] = value(name);
    }
    if let Some(description) = &app.description {
        table["description"] = value(description);
    }
    if let Some(visibility) = &app.visibility {
        table["visibility"] = value(visibility);
    }
    if let Some(link_access) = &app.link_access {
        table["link_access"] = value(link_access);
    }
    if let Some(allow_remixing) = app.allow_remixing {
        table["allow_remixing"] = value(allow_remixing);
    }
    if let Some(remix_only) = app.remix_only {
        table["remix_only"] = value(remix_only);
    }
    if let Some(orientation) = &app.orientation {
        table["orientation"] = value(orientation);
    }
    if let Some(rating) = app.content_rating {
        table["content_rating"] = value(rating.as_str());
    }
    if let Some(neutral) = app.language_neutral {
        table["language_neutral"] = value(neutral);
    }
    for (field, values) in [("languages", &app.languages), ("tags", &app.tags)] {
        let Some(tags) = values else { continue };
        let mut array = Array::new();
        for tag in tags {
            array.push(tag);
        }
        table[field] = value(array);
    }
    if let Some(thumbnail) = &app.thumbnail {
        table["thumbnail"] = value(thumbnail.to_string_lossy().as_ref());
    }
    table
}

pub(super) fn parse_app_config(document: &DocumentMut) -> Result<Option<AppConfig>> {
    let Some(app) = document.get("app") else {
        return Ok(None);
    };
    let app = app
        .as_table()
        .context("maypop.toml [app] must be a table")?;
    let string = |name: &str| -> Result<Option<String>> {
        app.get(name)
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .with_context(|| format!("maypop.toml app.{name} must be a string"))
            })
            .transpose()
    };
    let boolean = |name: &str| -> Result<Option<bool>> {
        app.get(name)
            .map(|item| {
                item.as_bool()
                    .with_context(|| format!("maypop.toml app.{name} must be a boolean"))
            })
            .transpose()
    };
    let name = string("name")?;
    if name.as_ref().is_some_and(|name| name.trim().is_empty()) {
        bail!("maypop.toml app.name cannot be empty");
    }
    let visibility = string("visibility")?;
    if visibility
        .as_deref()
        .is_some_and(|value| !matches!(value, "private" | "unlisted" | "public"))
    {
        bail!("maypop.toml app.visibility must be private, unlisted, or public");
    }
    let link_access = string("link_access")?;
    if link_access
        .as_deref()
        .is_some_and(|value| !matches!(value, "request" | "view" | "use"))
    {
        bail!("maypop.toml app.link_access must be request, view, or use");
    }
    let orientation = string("orientation")?;
    if orientation
        .as_deref()
        .is_some_and(|value| !matches!(value, "portrait" | "landscape" | "both"))
    {
        bail!("maypop.toml app.orientation must be portrait, landscape, or both");
    }
    let list = |field: &str| {
        app.get(field)
            .map(|item| {
                let values = item.as_array().with_context(|| {
                    format!("maypop.toml app.{field} must be an array of strings")
                })?;
                values
                    .iter()
                    .map(|value| {
                        value.as_str().map(str::to_string).with_context(|| {
                            format!("maypop.toml app.{field} must contain only strings")
                        })
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()
    };
    let allow_remixing = boolean("allow_remixing")?;
    let remix_only = boolean("remix_only")?;
    if remix_only == Some(true) && allow_remixing == Some(false) {
        bail!("maypop.toml app.remix_only = true needs app.allow_remixing = true");
    }
    let thumbnail = string("thumbnail")?.map(PathBuf::from);
    if let Some(thumbnail) = &thumbnail {
        let text = thumbnail.to_string_lossy();
        if text.starts_with("/_shelf/") {
            if super::shelf_thumbnail_name(&text).is_none() {
                bail!("app.thumbnail is not a shelf path");
            }
            if !crate::auth::shelf_folder_enabled() {
                bail!("app.thumbnail on the shelf is refused while the shelf folder is off");
            }
        } else {
            require_safe_relative_path(thumbnail, "app.thumbnail")?;
        }
    }
    Ok(Some(AppConfig {
        name,
        description: string("description")?,
        visibility,
        link_access,
        allow_remixing,
        remix_only,
        orientation,
        content_rating: string("content_rating")?
            .as_deref()
            .map(ContentRating::parse)
            .transpose()?,
        tags: list("tags")?,
        languages: list("languages")?
            .map(maypop_product_manifest::discovery::languages)
            .transpose()
            .map_err(anyhow::Error::msg)?,
        language_neutral: boolean("language_neutral")?,
        thumbnail,
    }))
}

#[cfg(test)]
mod tests {
    use maypop_product_manifest::{Kind, Product, Tier, parse};

    const PLAN: &str = r#"
        [[products]]
        sku = "supporter"
        name = "Supporter"
        kind = "monthly"
        price = 499
        tier = { group = "membership", rank = 1 }
    "#;

    fn declared(raw: &str) -> Result<Option<Vec<Product>>, String> {
        parse(&raw.parse().unwrap())
    }

    #[test]
    fn a_manifest_distinguishes_no_declarations_from_an_empty_catalog() {
        assert_eq!(declared("[build]").unwrap(), None);
        assert_eq!(declared("products = []").unwrap(), Some(vec![]));
        let products = declared(PLAN).unwrap().unwrap();
        assert_eq!(
            products[0],
            Product {
                sku: "supporter".into(),
                name: "Supporter".into(),
                kind: Kind::Monthly,
                price: 499,
                tier: Some(Tier {
                    group: "membership".into(),
                    rank: 1
                }),
            }
        );
    }

    #[test]
    fn invalid_or_conflicting_declarations_refuse_the_whole_catalog() {
        for invalid in [
            PLAN.replace("499", "4.99"),
            PLAN.replace("499", "98"),
            PLAN.replace("monthly", "one_time"),
            PLAN.replace("rank = 1", "rank = 0"),
            PLAN.replace("membership", "Membership"),
            format!("{PLAN}{PLAN}"),
            format!("{PLAN}{}", PLAN.replace("supporter", "premium")),
        ] {
            assert!(declared(&invalid).is_err(), "{invalid}");
        }
    }
}
