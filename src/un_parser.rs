/// Parser for the UN Consolidated Sanctions List
/// Source: https://scsanctions.un.org/resources/xml/en/consolidated.xml
///
/// Schema summary:
///   <CONSOLIDATED_LIST>
///     <INDIVIDUALS>
///       <INDIVIDUAL>
///         <DATAID>, <FIRST_NAME>, <SECOND_NAME>, <THIRD_NAME>, <FOURTH_NAME>
///         <UN_LIST_TYPE>
///         <INDIVIDUAL_ALIAS>
///           <ALIAS_NAME>
///         </INDIVIDUAL_ALIAS>
///       </INDIVIDUAL>
///     </INDIVIDUALS>
///     <ENTITIES>
///       <ENTITY>
///         <DATAID>, <FIRST_NAME>   (entity name is in FIRST_NAME)
///         <ENTITY_ALIAS>
///           <ALIAS_NAME>
///         </ENTITY_ALIAS>
///       </ENTITY>
///     </ENTITIES>
///   </CONSOLIDATED_LIST>

use quick_xml::Reader;
use quick_xml::events::Event;
use eyre::{Result, WrapErr};
use crate::parser::SdnEntry;

#[derive(Debug, PartialEq)]
enum Ctx {
    Root,
    Individuals,
    Individual,
    IndividualAlias,
    Entities,
    Entity,
    EntityAlias,
    Other,
}

pub fn parse_un(path: &str) -> Result<Vec<SdnEntry>> {
    let mut reader = Reader::from_file(path)
        .wrap_err("Failed to open UN consolidated list")?;
    reader.config_mut().trim_text(true);

    let mut entries:      Vec<SdnEntry>  = Vec::with_capacity(5_000);
    let mut current:      Option<SdnEntry> = None;
    let mut current_text: String           = String::with_capacity(64);
    let mut stack:        Vec<Ctx>         = vec![Ctx::Root];
    let mut buf:          Vec<u8>          = Vec::with_capacity(1024);

    // Accumulate name parts for individuals
    let mut first:  Option<String> = None;
    let mut second: Option<String> = None;
    let mut third:  Option<String> = None;
    let mut fourth: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                current_text.clear();
                let ctx = match e.name().as_ref() {
                    b"INDIVIDUALS"      => Ctx::Individuals,
                    b"INDIVIDUAL"       => {
                        current = Some(SdnEntry {
                            uid:          None,
                            primary_name: String::new(),
                            aliases:      Vec::new(),
                            sdn_type:     "Individual".to_string(),
                            programs:     Vec::new(),
                            source_list:  "UN".to_string(),
                        });
                        first  = None;
                        second = None;
                        third  = None;
                        fourth = None;
                        Ctx::Individual
                    }
                    b"INDIVIDUAL_ALIAS" => Ctx::IndividualAlias,
                    b"ENTITIES"         => Ctx::Entities,
                    b"ENTITY"           => {
                        current = Some(SdnEntry {
                            uid:          None,
                            primary_name: String::new(),
                            aliases:      Vec::new(),
                            sdn_type:     "Entity".to_string(),
                            programs:     Vec::new(),
                            source_list:  "UN".to_string(),
                        });
                        first = None;
                        Ctx::Entity
                    }
                    b"ENTITY_ALIAS"     => Ctx::EntityAlias,
                    _                   => Ctx::Other,
                };
                stack.push(ctx);
            }

            Ok(Event::End(ref e)) => {
                let parent = stack.get(stack.len().saturating_sub(2));

                match e.name().as_ref() {
                    b"INDIVIDUAL" => {
                        if let Some(mut entry) = current.take() {
                            // Build primary name from parts
                            let name = [&first, &second, &third, &fourth]
                                .iter()
                                .filter_map(|p| p.as_deref())
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join(" ");
                            if !name.is_empty() {
                                entry.primary_name = name;
                                entries.push(entry);
                            }
                        }
                        first  = None;
                        second = None;
                        third  = None;
                        fourth = None;
                    }
                    b"ENTITY" => {
                        if let Some(mut entry) = current.take() {
                            if let Some(n) = first.take() {
                                if !n.is_empty() {
                                    entry.primary_name = n;
                                    entries.push(entry);
                                }
                            }
                        }
                        first = None;
                    }
                    b"FIRST_NAME" => {
                        let text = std::mem::take(&mut current_text);
                        match parent {
                            Some(Ctx::Individual) => first  = Some(text),
                            Some(Ctx::Entity)     => first  = Some(text),
                            _ => {}
                        }
                    }
                    b"SECOND_NAME" => {
                        if matches!(parent, Some(Ctx::Individual)) {
                            second = Some(std::mem::take(&mut current_text));
                        }
                    }
                    b"THIRD_NAME" => {
                        if matches!(parent, Some(Ctx::Individual)) {
                            third = Some(std::mem::take(&mut current_text));
                        }
                    }
                    b"FOURTH_NAME" => {
                        if matches!(parent, Some(Ctx::Individual)) {
                            fourth = Some(std::mem::take(&mut current_text));
                        }
                    }
                    b"DATAID" => {
                        if let Some(ref mut entry) = current {
                            if entry.uid.is_none() {
                                if let Ok(uid) = current_text.trim().parse::<u32>() {
                                    entry.uid = Some(uid);
                                }
                            }
                        }
                    }
                    b"UN_LIST_TYPE" => {
                        if let Some(ref mut entry) = current {
                            let list_type = std::mem::take(&mut current_text);
                            if !list_type.is_empty() {
                                entry.programs.push(list_type);
                            }
                        }
                    }
                    b"ALIAS_NAME" => {
                        // Used by both INDIVIDUAL_ALIAS and ENTITY_ALIAS
                        if let Some(ref mut entry) = current {
                            let alias = std::mem::take(&mut current_text);
                            if !alias.is_empty() {
                                entry.aliases.push(alias);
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

            Err(e) => return Err(eyre::eyre!("UN XML parse error: {:?}", e)),

            _ => {}
        }
        buf.clear();
    }

    Ok(entries)
}
