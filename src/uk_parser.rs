/// Parser for the UK Sanctions List (FCDO)
/// Source: https://sanctionslist.fcdo.gov.uk/docs/UK-Sanctions-List.xml
///
/// Schema:
///   <Designations>
///     <Designation>
///       <UniqueID>AFG0001</UniqueID>
///       <OFSIGroupID>12703</OFSIGroupID>
///       <RegimeName>Afghanistan</RegimeName>
///       <DesignationType>Individual|Entity|Ship</DesignationType>
///       <Names>
///         <Name>
///           <Name6>Full name or entity name</Name6>
///           <NameType>Primary Name|Alias</NameType>
///         </Name>
///       </Names>
///     </Designation>
///   </Designations>
///
/// Name6 contains the full name as a single string for both individuals and entities.

use quick_xml::Reader;
use quick_xml::events::Event;
use eyre::{Result, WrapErr};
use crate::parser::SdnEntry;

#[derive(Debug, PartialEq)]
enum Ctx {
    Root,
    Designation,
    Names,
    Name,
    Other,
}

pub fn parse_uk(path: &str) -> Result<Vec<SdnEntry>> {
    let mut reader = Reader::from_file(path)
        .wrap_err("Failed to open UK sanctions list")?;
    reader.config_mut().trim_text(true);

    let mut entries:       Vec<SdnEntry>    = Vec::with_capacity(10_000);
    let mut current:       Option<SdnEntry> = None;
    let mut current_text:  String           = String::with_capacity(64);
    let mut stack:         Vec<Ctx>         = vec![Ctx::Root];
    let mut buf:           Vec<u8>          = Vec::with_capacity(1024);

    // Per-Name state
    let mut name6:     String = String::new();
    let mut name_type: String = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                current_text.clear();
                // Strip namespace prefix if present
                let local = local_name(e.name().as_ref());
                let ctx = match local.as_slice() {
                    b"Designation" => {
                        current = Some(SdnEntry {
                            uid:          None,
                            primary_name: String::new(),
                            aliases:      Vec::new(),
                            sdn_type:     "Entity".to_string(),
                            programs:     Vec::new(),
                            source_list:  "UK".to_string(),
                        });
                        Ctx::Designation
                    }
                    b"Names" => Ctx::Names,
                    b"Name"  => {
                        name6.clear();
                        name_type.clear();
                        Ctx::Name
                    }
                    _ => Ctx::Other,
                };
                stack.push(ctx);
            }

            Ok(Event::End(ref e)) => {
                let local = local_name(e.name().as_ref());
                let parent = stack.get(stack.len().saturating_sub(2));

                match local.as_slice() {
                    b"Designation" => {
                        if let Some(entry) = current.take() {
                            if !entry.primary_name.is_empty() {
                                entries.push(entry);
                            }
                        }
                    }
                    b"Name" => {
                        // Commit this name to the current entry
                        if !name6.is_empty() {
                            if let Some(ref mut entry) = current {
                                let is_primary = name_type.is_empty()
                                    || name_type.to_lowercase().contains("primary");
                                if is_primary && entry.primary_name.is_empty() {
                                    entry.primary_name = name6.clone();
                                } else if !entry.aliases.contains(&name6) {
                                    entry.aliases.push(name6.clone());
                                }
                            }
                        }
                        name6.clear();
                        name_type.clear();
                    }
                    b"Name6" => {
                        if matches!(parent, Some(Ctx::Name)) {
                            name6 = std::mem::take(&mut current_text);
                        }
                    }
                    b"NameType" => {
                        if matches!(parent, Some(Ctx::Name)) {
                            name_type = std::mem::take(&mut current_text);
                        }
                    }
                    b"UniqueID" => {
                        // UniqueID is alphanumeric e.g. "AFG0001" — store hash as uid
                        if let Some(ref mut entry) = current {
                            if entry.uid.is_none() {
                                // Use OFSIGroupID if available, otherwise skip uid
                                let _ = std::mem::take(&mut current_text);
                            }
                        }
                    }
                    b"OFSIGroupID" => {
                        if let Some(ref mut entry) = current {
                            if entry.uid.is_none() {
                                if let Ok(uid) = current_text.trim().parse::<u32>() {
                                    entry.uid = Some(uid);
                                }
                            }
                        }
                    }
                    b"DesignationType" => {
                        if let Some(ref mut entry) = current {
                            let t = current_text.trim().to_string();
                            entry.sdn_type = if t.to_lowercase().contains("individual") {
                                "Individual".to_string()
                            } else if t.to_lowercase().contains("ship") {
                                "Ship".to_string()
                            } else {
                                "Entity".to_string()
                            };
                        }
                    }
                    b"RegimeName" => {
                        if let Some(ref mut entry) = current {
                            let regime = std::mem::take(&mut current_text);
                            if !regime.is_empty() {
                                entry.programs.push(regime);
                            }
                        }
                    }
                    _ => {}
                }

                stack.pop();
                current_text.clear();
            }

            Ok(Event::Text(e)) => {
                current_text.push_str(&e.unescape().unwrap_or_default());
            }

            Ok(Event::Eof) => break,

            Err(e) => return Err(eyre::eyre!("UK XML parse error: {:?}", e)),

            _ => {}
        }
        buf.clear();
    }

    Ok(entries)
}

/// Strip XML namespace prefix — "ns:LocalName" → b"LocalName"
fn local_name(name: &[u8]) -> Vec<u8> {
    if let Some(pos) = name.iter().position(|&b| b == b':') {
        name[pos + 1..].to_vec()
    } else {
        name.to_vec()
    }
}
