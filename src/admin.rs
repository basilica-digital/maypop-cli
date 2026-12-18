use super::*;

#[cfg(feature = "admin")]
pub(super) async fn run_admin(
    url: &str,
    profile: Option<&str>,
    token_override: Option<credentials::TokenOverride<'_>>,
    command: Commands,
) -> Result<()> {
    let token = match token_override {
        Some(token) => Some(token.for_api(url)?.to_string()),
        None => credentials::token_for(url, profile)?,
    };
    let mut headers = header::HeaderMap::new();
    if let Some(token) = token {
        let auth_value = format!("Bearer {}", token);
        headers.insert(
            header::AUTHORIZATION,
            header::HeaderValue::from_str(&auth_value)?,
        );
    }

    let client = Client::builder().default_headers(headers).build()?;

    match command {
        Commands::Health => {
            let res = client.get(format!("{url}/health")).send().await?;
            println!("Status: {}", res.status());
            println!("{}", res.text().await?);
        }
        Commands::Presign { cid } => {
            let payload = json!({ "cid": cid });
            let res = client
                .post(format!("{url}/uploads/presign"))
                .json(&payload)
                .send()
                .await?;
            println!("Status: {}", res.status());
            println!("{}", res.text().await?);
        }
        Commands::Pull { cookie } => {
            let cookie_val: serde_json::Value = cookie.map_or(json!(null), |c| {
                serde_json::from_str(&c).unwrap_or(json!(c))
            });

            let payload = json!({
                "profileID": "maypop-cli-profile",
                "clientID": "maypop-cli-client",
                "cookie": cookie_val,
                "pullVersion": 1
            });
            let res = client
                .post(format!("{url}/replicache/pull"))
                .json(&payload)
                .send()
                .await?;
            println!("Status: {}", res.status());
            if let Ok(json_res) = res.json::<serde_json::Value>().await {
                println!("{}", serde_json::to_string_pretty(&json_res)?);
            }
        }
        Commands::Explore { query, limit } => {
            let mut req = client.get(format!("{url}/apps/custom?sort=new"));

            if let Some(q) = query {
                req = req.query(&[("q", q)]);
            }
            if let Some(l) = limit {
                req = req.query(&[("limit", l.to_string())]);
            }

            let res = req.send().await?;
            println!("Status: {}", res.status());
            if let Ok(json_res) = res.json::<serde_json::Value>().await {
                println!("{}", serde_json::to_string_pretty(&json_res)?);
            }
        }
        Commands::ExploreCustom {
            query,
            page,
            limit,
            debug,
        } => {
            let mut req = client.get(format!("{url}/apps/custom"));

            if let Some(q) = query {
                req = req.query(&[("q", q)]);
            }
            if let Some(p) = page {
                req = req.query(&[("page", p.to_string())]);
            }
            if let Some(l) = limit {
                req = req.query(&[("limit", l.to_string())]);
            }
            if debug {
                req = req.query(&[("debug", "true")]);
            }

            let res = req.send().await?;
            println!("Status: {}", res.status());
            if let Ok(json_res) = res.json::<serde_json::Value>().await {
                println!("{}", serde_json::to_string_pretty(&json_res)?);
            }
        }
        Commands::CreateApp {
            name,
            description,
            content_cid,
            visibility,
            id,
            bundle_path,
            bundle_entry,
        } => {
            let actual_cid = if let Some(cid) = content_cid {
                cid
            } else if let Some(path) = bundle_path {
                bundle_upload::upload_directory(
                    &client,
                    url,
                    std::path::Path::new(&path),
                    &bundle_entry,
                    bundle_upload::Routing::Spa,
                )
                .await?
            } else {
                bail!("content CID or bundle path required");
            };

            let app_id = id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let client_group_id = uuid::Uuid::new_v4().to_string();
            let client_id = uuid::Uuid::new_v4().to_string();

            let payload = json!({
                "pushVersion": 1,
                "profileID": "maypop-cli-profile",
                "clientGroupID": client_group_id,
                "mutations": [
                    {
                        "clientID": client_id,
                        "id": 1, // Optimistic mutation ID
                        "name": "createApp",
                        "args": {
                            "id": app_id,
                            "name": name,
                            "description": description,
                            "contentCid": actual_cid,
                            "visibility": visibility
                        }
                    }
                ]
            });
            let res = client
                .post(format!("{url}/replicache/push"))
                .json(&payload)
                .send()
                .await?;

            if !res.status().is_success() {
                let status = res.status();
                let body = res.text().await.unwrap_or_default();
                bail!("server returned status {status}\n{body}\n\nHint: run `maypop auth` first");
            }
            println!("Status: {}", res.status());
            println!("Created App ID: {}", app_id);
        }
        Commands::Screenshot {
            id,
            output,
            width,
            height,
            full_page,
        } => {
            let mut req = client.get(format!("{url}/apps/{id}/screenshot"));
            if let Some(w) = width {
                req = req.query(&[("width", w.to_string())]);
            }
            if let Some(h) = height {
                req = req.query(&[("height", h.to_string())]);
            }
            if full_page {
                req = req.query(&[("fullPage", "true")]);
            }

            let res = req.send().await?;
            if !res.status().is_success() {
                let status = res.status();
                let body = res.text().await.unwrap_or_default();
                bail!("server returned status {status}\n{body}\n\nHint: run `maypop auth` first");
            }
            println!("Status: {}", res.status());

            let path = output.unwrap_or_else(|| format!("{id}.png"));
            let bytes = res.bytes().await?;
            std::fs::write(&path, &bytes)?;
            println!("Wrote {} bytes to {}", bytes.len(), path);
        }
        Commands::UploadBundle { path, entry } => {
            let bundle_id = bundle_upload::upload_directory(
                &client,
                url,
                std::path::Path::new(&path),
                &entry,
                bundle_upload::Routing::Spa,
            )
            .await?;
            println!("Successfully uploaded and confirmed bundle!");
            println!("Bundle ID: {}", bundle_id);
        }
        _ => unreachable!("public commands are handled before admin dispatch"),
    }

    Ok(())
}
