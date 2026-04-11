/// Parser for the EU Financial Sanctions List (Full XML, format 1.1)
/// Source: https://webgate.ec.europa.eu/fsd/fsf/public/files/xmlFullSanctionsList_1_1/content?token=dG9rZW4tMjAxNw
///
/// Schema:
///   <export xmlns="http://eu.europa.ec/fpi/fsd/export">
///     <sanctionEntity euReferenceNumber="EU.27.28">
///       <subjectType code="person|entity" classificationCode="P|E"/>
///       <nameAlias
///           firstName="Saddam"
///           lastName="Hussein Al-Tikriti"
///           wholeName="Saddam Hussein Al-Tikriti"
///           strong="true" />
///       <regulation programme="IRQ" numberTitle="1210/2003"/>
///     </sanctionEntity>
///   </export>
///
/// Uses XML namespace — quick-xml returns full namespace URIs in element names
/// when using namespace-aware mode. We strip namespace prefixes via local_name().

use quick_xml::Reader;
use quick_xml::events::Event;
use eyre::{Result, WrapErr};
use crate::parser::SdnEntry;

fn attr_value(e: &quick_xml::events::BytesStart, name: &[u8]) -> Option<String> {
    e.attributes()
        .filter_map(|a| a.ok())
        .find(|a| {
            // Match both namespaced and plain attribute names
            let key = a.key.as_ref();
            key == name || key.ends_with(name)
        })
        .and_then(|a| String::from_utf8(a.value.to_vec()).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn build_name(first: &str, middle: &str, last: &str, whole: &str) -> Option<String> {
    if !whole.is_empty() {
        return Some(whole.to_string());
    }
    let parts: Vec<&str> = [first, middle, last]
        .iter()
        .copied()
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() { None } else { Some(parts.join(" ")) }
}

/// Strip XML namespace prefix or URI
fn local_name(name: &[u8]) -> Vec<u8> {
    // Handle both "prefix:local" and "{uri}local" forms
    if let Some(pos) = name.iter().rposition(|&b| b == b':' || b == b'}') {
        name[pos + 1..].to_vec()
    } else {
        name.to_vec()
    }
}

pub fn parse_eu(path: &str) -> Result<Vec<SdnEntry>> {
    let mut reader = Reader::from_file(path)
        .wrap_err("Failed to open EU sanctions list")?;
    reader.config_mut().trim_text(true);

    let mut entries:  Vec<SdnEntry>    = Vec::with_capacity(10_000);
    let mut current:  Option<SdnEntry> = None;
    let mut names:    Vec<String>      = Vec::new();
    let mut buf:      Vec<u8>          = Vec::with_capacity(1024);

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let local = local_name(e.name().as_ref());

                match local.as_slice() {
                    b"sanctionEntity" => {
                        let eu_ref = attr_value(e, b"euReferenceNumber")
                            .unwrap_or_else(|| "EU".to_string());
                        current = Some(SdnEntry {
                            uid:          None,
                            primary_name: String::new(),
                            aliases:      Vec::new(),
                            sdn_type:     "Entity".to_string(),
                            programs:     vec![eu_ref],
                            source_list:  "EU".to_string(),
                        });
                        names.clear();
                    }
                    b"subjectType" => {
                        if let Some(ref mut entry) = current {
                            let code = attr_value(e, b"classificationCode")
                                .unwrap_or_default();
                            entry.sdn_type = if code == "P" {
                                "Individual".to_string()
                            } else {
                                "Entity".to_string()
                            };
                        }
                    }
                    b"nameAlias" => {
                        if current.is_some() {
                            let first  = attr_value(e, b"firstName").unwrap_or_default();
                            let middle = attr_value(e, b"middleName").unwrap_or_default();
                            let last   = attr_value(e, b"lastName").unwrap_or_default();
                            let whole  = attr_value(e, b"wholeName").unwrap_or_default();

                            if let Some(name) = build_name(&first, &middle, &last, &whole) {
                                names.push(name);
                            }
                        }
                    }
                    b"regulation" => {
                        if let Some(ref mut entry) = current {
                            if let Some(prog) = attr_value(e, b"programme") {
                                if !entry.programs.contains(&prog) {
                                    entry.programs.push(prog);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            Ok(Event::End(ref e)) => {
                let local = local_name(e.name().as_ref());
                if local == b"sanctionEntity" {
                    if let Some(mut entry) = current.take() {
                        if !names.is_empty() {
                            entry.primary_name = names.remove(0);
                            entry.aliases      = names.drain(..).collect();
                            if !entry.primary_name.is_empty() {
                                entries.push(entry);
                            }
                        }
                    }
                    names.clear();
                }
            }

            Ok(Event::Eof) => break,

            Err(e) => return Err(eyre::eyre!("EU XML parse error: {:?}", e)),

            _ => {}
        }
        buf.clear();
    }

    Ok(entries)
}
