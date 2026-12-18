pub fn base_language(tag: &str) -> Option<String> {
    let mut parts = tag.split('-');
    let base = parts.next()?.to_ascii_lowercase();
    if parts.any(|part| {
        !(1..=8).contains(&part.len()) || !part.bytes().all(|c| c.is_ascii_alphanumeric())
    }) {
        return None;
    }
    const CODES: &str = "aa ab ae af ak am an ar as av ay az ba be bg bh bi bm bn bo br bs ca ce ch co cr cs cu cv cy da de dv dz ee el en eo es et eu fa ff fi fj fo fr fy ga gd gl gn gu gv ha he hi ho hr ht hu hy hz ia id ie ig ii ik io is it iu ja jv ka kg ki kj kk kl km kn ko kr ks ku kv kw ky la lb lg li ln lo lt lu lv mg mh mi mk ml mn mr ms mt my na nb nd ne ng nl nn no nr nv ny oc oj om or os pa pi pl ps pt qu rm rn ro ru rw sa sc sd se sg si sk sl sm sn so sq sr ss st su sv sw ta te tg th ti tk tl tn to tr ts tt tw ty ug uk ur uz ve vi vo wa wo xh yi yo za zh zu";
    CODES
        .split_whitespace()
        .any(|code| code == base)
        .then_some(base)
}

pub fn languages(values: Vec<String>) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    for value in values {
        let item = base_language(&value)
            .ok_or_else(|| format!("invalid app.languages value {value:?}"))?;
        if !result.contains(&item) {
            result.push(item);
        }
    }
    Ok(result)
}
