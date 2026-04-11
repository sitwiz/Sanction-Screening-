use quick_xml::Reader;
use quick_xml::events::Event;
use eyre::{Result, WrapErr};

#[derive(Debug, Clone)]
pub struct SdnEntry {
    pub uid:          Option<u32>,
    pub primary_name: String,
    pub aliases:      Vec<String>,
    pub sdn_type:     String,
    pub programs:     Vec<String>,
    pub source_list:  String,       // e.g. "OFAC", "UN", "EU", "HMT", "DFAT"
}

impl SdnEntry {
    pub fn all_names(&self) -> Vec<&str> {
        let mut names = vec![self.primary_name.as_str()];
        for alias in &self.aliases {
            names.push(alias.as_str());
        }
        names
    }
}

#[derive(Default)]
struct NameParts {
    first:  Option<String>,
    middle: Option<String>,
    last:   Option<String>,
}

impl NameParts {
    fn set_first(&mut self, val: String) {
        if self.first.is_none() { self.first = Some(val); }
    }
    fn set_middle(&mut self, val: String) {
        if self.middle.is_none() { self.middle = Some(val); }
    }
    fn set_last(&mut self, val: String) {
        if self.last.is_none() { self.last = Some(val); }
    }
    fn build(self) -> Option<String> {
        let parts: Vec<String> = [self.first, self.middle, self.last]
            .into_iter()
            .flatten()
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(normalize(parts.join(" ")))
        }
    }
}

fn normalize(s: String) -> String {
    let mut out = String::with_capacity(s.len());
    let mut first = true;
    for part in s.split_whitespace() {
        if !first { out.push(' '); }
        out.push_str(part);
        first = false;
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
enum Context {
    Root,
    Entry,
    Aka,
    Other,
}

fn parent_context(stack: &[Context]) -> Context {
    if stack.len() >= 2 {
        stack[stack.len() - 2].clone()
    } else {
        Context::Root
    }
}

pub fn parse_sdn(path: &str) -> Result<Vec<SdnEntry>> {
    let mut reader = Reader::from_file(path)
        .wrap_err("Failed to open SDN file")?;
    reader.config_mut().trim_text(true);

    let mut entries:       Vec<SdnEntry>     = Vec::with_capacity(20_000);
    let mut current:       Option<SdnEntry>  = None;
    let mut primary_name:  NameParts         = NameParts::default();
    let mut current_alias: Option<NameParts> = None;
    let mut current_text:  String            = String::with_capacity(64);
    let mut context_stack: Vec<Context>      = Vec::with_capacity(16);
    context_stack.push(Context::Root);
    let mut buf: Vec<u8> = Vec::with_capacity(1024);

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                current_text.clear();
                match e.name().as_ref() {
                    b"sdnEntry" => {
                        current = Some(SdnEntry {
                            uid:          None,
                            primary_name: String::new(),
                            aliases:      Vec::new(),
                            sdn_type:     String::new(),
                            programs:     Vec::new(),
                            source_list:  "OFAC".to_string(),
                        });
                        primary_name = NameParts::default();
                        context_stack.push(Context::Entry);
                    }
                    b"aka" => {
                        current_alias = Some(NameParts::default());
                        context_stack.push(Context::Aka);
                    }
                    _ => {
                        context_stack.push(Context::Other);
                    }
                }
            }

            Ok(Event::End(ref e)) => {
                let parent = parent_context(&context_stack);

                match e.name().as_ref() {
                    b"sdnEntry" => {
                        if let Some(mut entry) = current.take() {
                            entry.primary_name = primary_name
                                .build()
                                .unwrap_or_default();
                            entries.push(entry);
                        }
                        primary_name = NameParts::default();
                    }
                    b"aka" => {
                        if let Some(alias) = current_alias.take() {
                            if let Some(ref mut entry) = current {
                                if let Some(name) = alias.build() {
                                    entry.aliases.push(name);
                                }
                            }
                        }
                    }
                    b"uid" => {
                        if let Some(ref mut entry) = current {
                            if entry.uid.is_none() {
                                if let Ok(uid) = current_text.trim().parse::<u32>() {
                                    entry.uid = Some(uid);
                                }
                            }
                        }
                    }
                    b"firstName" => {
                        let text = std::mem::take(&mut current_text);
                        match parent {
                            Context::Aka => {
                                if let Some(ref mut alias) = current_alias {
                                    alias.set_first(text);
                                }
                            }
                            _ => primary_name.set_first(text),
                        }
                    }
                    b"middleName" => {
                        let text = std::mem::take(&mut current_text);
                        match parent {
                            Context::Aka => {
                                if let Some(ref mut alias) = current_alias {
                                    alias.set_middle(text);
                                }
                            }
                            _ => primary_name.set_middle(text),
                        }
                    }
                    b"lastName" => {
                        let text = std::mem::take(&mut current_text);
                        match parent {
                            Context::Aka => {
                                if let Some(ref mut alias) = current_alias {
                                    alias.set_last(text);
                                }
                            }
                            _ => primary_name.set_last(text),
                        }
                    }
                    b"sdnType" => {
                        if let Some(ref mut entry) = current {
                            entry.sdn_type = std::mem::take(&mut current_text);
                        }
                    }
                    b"program" => {
                        if let Some(ref mut entry) = current {
                            entry.programs.push(std::mem::take(&mut current_text));
                        }
                    }
                    _ => {}
                }

                match context_stack.pop() {
                    Some(_) => {}
                    None => return Err(eyre::eyre!("Context stack underflow")),
                }
                current_text.clear();
            }

            Ok(Event::Text(e)) => {
                current_text.push_str(&e.unescape().unwrap_or_default());
            }

            Ok(Event::Eof) => break,

            Err(e) => return Err(eyre::eyre!("XML parse error: {:?}", e)),

            _ => {}
        }
        buf.clear();
    }

    Ok(entries)
}
