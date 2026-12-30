use uuid::Uuid;

/// Length of the ID suffix in folder names. The first 12 hex digits of a UUIDv7
/// are its millisecond timestamp, so the suffix sorts by creation time.
pub const SHORT_ID_LEN: usize = 12;

const MAX_SLUG_LEN: usize = 60;

pub fn new_id() -> Uuid {
    Uuid::now_v7()
}

pub fn short_id(id: &Uuid) -> String {
    id.simple().to_string()[..SHORT_ID_LEN].to_string()
}

/// "Example Page Title!" becomes "Example-Page-Title".
pub fn slugify(title: &str) -> String {
    let mut slug = String::new();
    for word in title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if slug.len() + word.len() + 1 > MAX_SLUG_LEN && !slug.is_empty() {
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(word);
    }
    if slug.len() > MAX_SLUG_LEN {
        slug = slug.chars().take(MAX_SLUG_LEN).collect();
    }
    if slug.is_empty() {
        "Untitled".to_string()
    } else {
        slug
    }
}

pub fn folder_name(title: &str, id: &Uuid) -> String {
    format!("{}-{}", slugify(title), short_id(id))
}

/// Returns the short ID suffix of a design folder name, if it has one.
pub fn short_id_from_folder_name(name: &str) -> Option<&str> {
    let (_, suffix) = name.rsplit_once('-')?;
    let is_short_id =
        suffix.len() == SHORT_ID_LEN && suffix.chars().all(|c| c.is_ascii_hexdigit());
    is_short_id.then_some(suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugifies_titles() {
        assert_eq!(slugify("Example Page Title"), "Example-Page-Title");
        assert_eq!(
            slugify("Inspiration for the grid/terminal UI - PyCharm 2026.2"),
            "Inspiration-for-the-grid-terminal-UI-PyCharm-2026-2"
        );
        assert_eq!(slugify("  ***  "), "Untitled");
        assert_eq!(slugify("Café déjà vu"), "Café-déjà-vu");
        assert!(slugify(&"word ".repeat(100)).len() <= MAX_SLUG_LEN);
    }

    #[test]
    fn folder_names_end_with_parseable_short_id() {
        let id = new_id();
        let name = folder_name("Example Page Title", &id);
        assert!(name.starts_with("Example-Page-Title-"));
        assert_eq!(short_id_from_folder_name(&name), Some(short_id(&id).as_str()));
        assert_eq!(short_id_from_folder_name("Example-Page-Title"), None);
    }

    #[test]
    fn short_ids_sort_by_creation_time() {
        let first = new_id();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = new_id();
        assert!(short_id(&first) < short_id(&second));
    }
}
