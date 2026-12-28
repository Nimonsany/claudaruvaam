use regex::Regex;
use uuid::Uuid;

pub fn generate_slug(title: &str) -> String {
    let re = Regex::new(r"[^a-z0-9]+").unwrap();
    let slug = title
        .to_lowercase()
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == ' ' || c == '-' { c } else { ' ' })
        .collect::<String>();
    
    let slug = re.replace_all(&slug, "-");
    let slug = slug.trim_matches('-').to_string();
    
    if slug.is_empty() {
        format!("item-{}", &Uuid::new_v4().to_string()[..8])
    } else {
        slug
    }
}

pub fn unique_slug(base: &str) -> String {
    format!("{}-{}", base, &Uuid::new_v4().to_string()[..8])
}
