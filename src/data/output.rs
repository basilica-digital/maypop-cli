use super::*;

pub(super) fn print_json(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub(super) fn print_kv_page(page: &Value, json_output: bool) -> Result<()> {
    if json_output {
        return print_json(page);
    }
    let entries = array_field(page, "entries", "KV page")?;
    if entries.is_empty() {
        println!("No KV entries.");
    }
    for entry in entries {
        println!(
            "{}\t{} bytes\tauthor {}\tupdated {}",
            text_field(entry, "key")?,
            number_field(entry, "size")?,
            text_field(entry, "authorPseudonymousMemberId")?,
            text_field(entry, "updatedAt")?
        );
    }
    print_cursor(page);
    Ok(())
}

pub(super) fn print_drive_page(page: &Value, json_output: bool) -> Result<()> {
    if json_output {
        return print_json(page);
    }
    let files = array_field(page, "files", "Drive page")?;
    if files.is_empty() {
        println!("No Drive files.");
    }
    for file in files {
        println!(
            "{}\t{}\tauthor {}\tcreated {}",
            text_field(file, "name")?,
            file_size(file),
            text_field(file, "authorPseudonymousMemberId")?,
            text_field(file, "createdAt")?
        );
    }
    print_cursor(page);
    Ok(())
}

fn print_cursor(page: &Value) {
    if let Some(cursor) = page.get("nextCursor").and_then(Value::as_str) {
        println!("Next cursor: {cursor}");
    }
}

pub(super) fn print_kv_set(key: &str, outcome: &KvSetOutcome, json_output: bool) -> Result<()> {
    match outcome {
        KvSetOutcome::DryRun {
            new_entry,
            old_value,
            new_value,
        } => {
            let machine = if *new_entry {
                json!({
                    "dryRun": true,
                    "action": "set",
                    "key": key,
                    "newEntry": true,
                    "newValue": new_value,
                })
            } else {
                json!({
                    "dryRun": true,
                    "action": "set",
                    "key": key,
                    "newEntry": false,
                    "oldValue": old_value,
                    "newValue": new_value,
                })
            };
            if json_output {
                return print_json(&machine);
            }
            let new_text = serde_json::to_string_pretty(new_value)?;
            if *new_entry {
                println!("Would create KV entry `{key}` (new entry).");
                println!("Value: {new_text}");
            } else {
                let old_text =
                    serde_json::to_string_pretty(old_value.as_ref().unwrap_or(&Value::Null))?;
                println!("Would update KV entry `{key}`.");
                println!("Old: {old_text}");
                println!("New: {new_text}");
            }
            println!("Run again with --yes to apply this change.");
        }
        KvSetOutcome::Applied(entry) => {
            if json_output {
                print_json(entry)?;
            } else {
                println!(
                    "Set KV entry `{key}` ({} bytes).",
                    entry.get("size").and_then(Value::as_i64).unwrap_or(0)
                );
            }
        }
    }
    Ok(())
}

pub(super) fn print_kv_rm(key: &str, outcome: &KvRemoveOutcome, json_output: bool) -> Result<()> {
    match outcome {
        KvRemoveOutcome::DryRun(entry) => {
            let machine = json!({
                "dryRun": true,
                "action": "delete",
                "key": key,
                "entry": entry,
            });
            if json_output {
                return print_json(&machine);
            }
            let value = serde_json::to_string_pretty(entry.get("value").unwrap_or(&Value::Null))?;
            println!(
                "Would delete KV entry `{key}` ({} bytes).",
                entry.get("size").and_then(Value::as_i64).unwrap_or(0)
            );
            println!("Value: {value}");
            println!("Run again with --yes to apply this change.");
        }
        KvRemoveOutcome::Applied => {
            if json_output {
                print_json(&json!({ "deleted": true, "key": key }))?;
            } else {
                println!("Deleted KV entry `{key}`.");
            }
        }
    }
    Ok(())
}

pub(super) fn print_drive_put(
    file: &Path,
    outcome: &DrivePutOutcome,
    json_output: bool,
) -> Result<()> {
    match outcome {
        DrivePutOutcome::DryRun {
            name,
            bytes,
            existing_count,
            newest,
        } => {
            let note = if *existing_count == 0 {
                "New file."
            } else {
                "Existing rows with this name stay. This adds another row with the same name, and drive get returns the newest."
            };
            let machine = json!({
                "dryRun": true,
                "action": "put",
                "name": name,
                "localFile": file,
                "bytes": bytes,
                "newFile": *existing_count == 0,
                "existingCount": existing_count,
                "existing": newest.as_ref().map(without_url),
                "note": note,
            });
            if json_output {
                return print_json(&machine);
            }
            println!(
                "Would file {} as Drive name `{name}` ({bytes} bytes).",
                file.display()
            );
            if *existing_count == 0 {
                println!("New file.");
            } else if *existing_count == 1 {
                println!(
                    "1 file named `{name}` already exists ({}). It stays; this adds another row with the same name, and `drive get` returns the newest.",
                    newest
                        .as_ref()
                        .map(describe_file)
                        .unwrap_or_else(|| "unknown type".into())
                );
            } else {
                println!(
                    "{existing_count} files named `{name}` already exist. The newest is {}. They stay; this adds another row with the same name, and `drive get` returns the newest.",
                    newest
                        .as_ref()
                        .map(describe_file)
                        .unwrap_or_else(|| "unknown type".into())
                );
            }
            println!("Run again with --yes to apply this change.");
        }
        DrivePutOutcome::Applied(file) => {
            if json_output {
                print_json(file)?;
            } else {
                println!(
                    "Added a Drive row named `{}` ({}).",
                    text_field(file, "name")?,
                    describe_file(file)
                );
            }
        }
    }
    Ok(())
}

pub(super) fn print_drive_rm(
    name: &str,
    outcome: &DriveRemoveOutcome,
    json_output: bool,
) -> Result<()> {
    match outcome {
        DriveRemoveOutcome::DryRun(files) => {
            let machine = json!({
                "dryRun": true,
                "action": "delete",
                "name": name,
                "count": files.len(),
                "files": files.iter().map(without_url).collect::<Vec<_>>(),
            });
            if json_output {
                return print_json(&machine);
            }
            println!("Would delete {} named `{name}`.", files_named(files.len()));
            for file in files {
                println!("  {}", describe_file(file));
            }
            println!("Run again with --yes to apply this change.");
        }
        DriveRemoveOutcome::Applied { count } => {
            if json_output {
                print_json(&json!({ "deleted": true, "name": name, "count": count }))?;
            } else {
                println!("Deleted {} named `{name}`.", files_named(*count));
            }
        }
    }
    Ok(())
}

fn files_named(count: usize) -> String {
    if count == 1 {
        "1 file".to_string()
    } else {
        format!("{count} files")
    }
}

pub(super) fn array_field<'a>(value: &'a Value, key: &str, kind: &str) -> Result<&'a Vec<Value>> {
    value
        .get(key)
        .and_then(Value::as_array)
        .with_context(|| format!("Maypop returned an unexpected {kind}"))
}

pub(super) fn text_field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .with_context(|| format!("Maypop response is missing {key}"))
}

fn number_field(value: &Value, key: &str) -> Result<i64> {
    value
        .get(key)
        .and_then(Value::as_i64)
        .with_context(|| format!("Maypop response is missing {key}"))
}

fn file_size(file: &Value) -> String {
    match file.get("size").and_then(Value::as_i64) {
        Some(size) => format!("{size} bytes"),
        None => "unknown size".to_string(),
    }
}

fn describe_file(file: &Value) -> String {
    let mime = file
        .get("mimeType")
        .and_then(Value::as_str)
        .unwrap_or("unknown type");
    match file.get("size").and_then(Value::as_i64) {
        Some(size) => format!("{size} bytes, {mime}"),
        None => mime.to_string(),
    }
}
