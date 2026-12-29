use chrono::{DateTime, FixedOffset};
use quick_xml::events::Event;
use quick_xml::Reader;

pub const FEED_URL: &str = "https://www.noob-club.ru/rss2.xml";
pub const LEAD_MAX_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub title: String,
    pub link: String,
    pub lead: String,
    pub guid: String,
    pub published: DateTime<FixedOffset>,
}

#[derive(Debug)]
pub enum FeedError {
    Http(String),
    Parse(String),
}

impl std::fmt::Display for FeedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FeedError::Http(text) => write!(f, "сеть: {text}"),
            FeedError::Parse(text) => write!(f, "разбор ленты: {text}"),
        }
    }
}

impl std::error::Error for FeedError {}

pub fn fetch(url: &str) -> Result<String, FeedError> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!(
            "morda-wow/",
            env!("CARGO_PKG_VERSION"),
            " (+https://www.noob-club.ru/)"
        ))
        .build()
        .map_err(|error| FeedError::Http(error.to_string()))?;
    let response = client
        .get(url)
        .send()
        .map_err(|error| FeedError::Http(error.to_string()))?;
    if !response.status().is_success() {
        return Err(FeedError::Http(format!("HTTP {}", response.status())));
    }
    response
        .text()
        .map_err(|error| FeedError::Http(error.to_string()))
}

pub fn parse_rss(xml: &str) -> Result<Vec<Item>, FeedError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut items = Vec::new();
    let mut current: Option<Raw> = None;
    let mut field: Option<Field> = None;
    let mut depth: usize = 0;
    let mut buffer = String::new();

    loop {
        let event = reader
            .read_event()
            .map_err(|error| FeedError::Parse(error.to_string()))?;
        match event {
            Event::Start(start) => {
                let name = start.name();
                let name = name.as_ref();
                if name == "item" {
                    current = Some(Raw::default());
                    field = None;
                    depth = 0;
                } else if field.is_some() {
                    // вложенная разметка внутри поля: копим текст, тег не переключает поле
                    depth += 1;
                } else if current.is_some() {
                    field = Field::from_name(name);
                    buffer.clear();
                    depth = 0;
                }
            }
            Event::Empty(start) => {
                if current.is_some() && field.is_none() {
                    if let Some(active) = Field::from_name(start.name().as_ref()) {
                        if let Some(raw) = current.as_mut() {
                            active.set_raw(raw, String::new());
                        }
                    }
                }
            }
            Event::Text(text) => {
                if field.is_some() {
                    buffer.push_str(&text.into_inner());
                }
            }
            Event::CData(data) => {
                if field.is_some() {
                    buffer.push_str(&data.into_inner());
                }
            }
            Event::GeneralRef(reference) => {
                if field.is_some() {
                    buffer.push('&');
                    buffer.push_str(&reference.into_inner());
                    buffer.push(';');
                }
            }
            Event::End(end) => {
                let name = end.name();
                let name = name.as_ref();
                if name == "item" {
                    if let Some(raw) = current.take() {
                        if let Some(item) = raw.finish() {
                            items.push(item);
                        }
                    }
                    field = None;
                    depth = 0;
                } else if let Some(active) = field {
                    if depth > 0 {
                        depth -= 1;
                    } else {
                        let value = unescape_entities(&buffer);
                        if let Some(raw) = current.as_mut() {
                            active.set_raw(raw, value);
                        }
                        field = None;
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    Ok(items)
}

/// Вырезает теги, раскрывает основные сущности и схлопывает пробелы.
pub fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                if in_tag {
                    in_tag = false;
                } else {
                    out.push(ch);
                }
            }
            _ if in_tag => {}
            _ => out.push(ch),
        }
    }
    let unescaped = out
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    unescaped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Обрезает по границе слова и добавляет многоточие.
pub fn truncate_words(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    let head: String = input.chars().take(max_chars).collect();
    let cut = match head.rfind(' ') {
        Some(index) if index > 0 => &head[..index],
        _ => head.as_str(),
    };
    format!("{}…", cut.trim_end())
}

#[derive(Default)]
struct Raw {
    title: String,
    link: String,
    description: String,
    guid: String,
    pub_date: String,
}

impl Raw {
    /// `None`, если дату не удалось разобрать: одна кривая новость не должна
    /// обнулять всю ленту.
    fn finish(self) -> Option<Item> {
        let published_text = self.pub_date.trim();
        let published = DateTime::parse_from_rfc2822(published_text).ok()?;
        let link = self.link.trim().to_string();
        let guid = {
            let quoted = self.guid.trim();
            if quoted.is_empty() {
                link.clone()
            } else {
                quoted.to_string()
            }
        };
        Some(Item {
            title: strip_html(&self.title),
            lead: truncate_words(&strip_html(&self.description), LEAD_MAX_CHARS),
            link,
            guid,
            published,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Link,
    Description,
    Guid,
    PubDate,
}

impl Field {
    fn from_name(name: &str) -> Option<Field> {
        match name {
            "title" => Some(Field::Title),
            "link" => Some(Field::Link),
            "description" => Some(Field::Description),
            "guid" => Some(Field::Guid),
            "pubDate" => Some(Field::PubDate),
            _ => None,
        }
    }

    fn set_raw(self, raw: &mut Raw, value: String) {
        match self {
            Field::Title => raw.title = value,
            Field::Link => raw.link = value,
            Field::Description => raw.description = value,
            Field::Guid => raw.guid = value,
            Field::PubDate => raw.pub_date = value,
        }
    }
}

/// Раскрывает сущности, не спотыкаясь на одиночных `&` внутри CDATA.
fn unescape_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let tail = &rest[position + 1..];
        match tail.find(';') {
            Some(end) if end <= 8 => {
                let name = &tail[..end];
                let decoded = match name {
                    "quot" => Some('"'),
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    _ => name
                        .strip_prefix('#')
                        .and_then(|code| {
                            if let Some(hex) =
                                code.strip_prefix('x').or_else(|| code.strip_prefix('X'))
                            {
                                u32::from_str_radix(hex, 16).ok()
                            } else {
                                code.parse::<u32>().ok()
                            }
                        })
                        .and_then(char::from_u32),
                };
                match decoded {
                    Some(character) => {
                        out.push(character);
                        rest = &tail[end + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = tail;
                    }
                }
            }
            _ => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../tests/fixtures/feed_sample.xml");

    #[test]
    fn parses_all_items_with_fields() {
        let items = parse_rss(SAMPLE).unwrap();
        assert_eq!(items.len(), 10);
        let first = &items[0];
        assert!(first.title.starts_with("Рыбомания Тернистой Долины"));
        assert_eq!(
            first.link,
            "https://www.noob-club.ru/index.php?topic=112599.0"
        );
        assert_eq!(first.guid, first.link);
        assert_eq!(first.published.to_rfc3339(), "2026-11-29T23:32:04+03:00");
        assert!(!first.lead.contains('<'), "HTML обязан быть вырезан");
        assert!(first.lead.chars().count() <= LEAD_MAX_CHARS + 1);
    }

    #[test]
    fn cdata_and_escaped_quotes_survive() {
        let xml = r#"<rss><channel><item><title>Заголовок</title><link>https://x/1</link>
            <description><![CDATA[Начало ]]>&quot;цитата&quot;<![CDATA[ конец]]></description>
            <pubDate>Sun, 29 Nov 2026 23:32:04 +0300</pubDate></item></channel></rss>"#;
        let items = parse_rss(xml).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].lead, "Начало \"цитата\" конец");
        assert_eq!(
            items[0].guid, "https://x/1",
            "guid берётся из ссылки, если его нет"
        );
    }

    #[test]
    fn sample_lead_has_no_markup_left() {
        let items = parse_rss(SAMPLE).unwrap();
        for item in &items {
            assert!(!item.lead.contains('<'), "тег в лиде: {}", item.lead);
            assert!(
                !item.lead.contains("&quot;"),
                "сущность в лиде: {}",
                item.lead
            );
            assert!(!item.lead.contains("]]>"), "CDATA в лиде: {}", item.lead);
        }
    }

    #[test]
    fn nested_markup_keeps_lead() {
        let xml = r#"<rss><channel><item><title>Игра</title><link>https://x/2</link>
            <description><div>Текст <b>жирный</b> и ещё</div></description>
            <pubDate>Sun, 29 Nov 2026 23:32:04 +0300</pubDate></item></channel></rss>"#;
        let items = parse_rss(xml).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].lead, "Текст жирный и ещё",
            "вложенные теги не убивают лид"
        );
    }

    #[test]
    fn bad_date_item_is_skipped_but_others_survive() {
        let xml = r#"<rss><channel>
            <item><title>A</title><link>https://x/1</link><description>a</description>
              <pubDate>Sun, 29 Nov 2026 23:32:04 +0300</pubDate></item>
            <item><title>B</title><link>https://x/2</link><description>b</description>
              <pubDate>когда-нибудь</pubDate></item>
            <item><title>C</title><link>https://x/3</link><description>c</description>
              <pubDate>Mon, 30 Nov 2026 01:00:00 +0300</pubDate></item>
        </channel></rss>"#;
        let items = parse_rss(xml).unwrap();
        assert_eq!(items.len(), 2, "новость с кривой датой пропускается");
        assert_eq!(items[0].title, "A");
        assert_eq!(items[1].title, "C");
    }

    #[test]
    fn empty_feed_is_empty_vec_not_error() {
        let items = parse_rss(r#"<?xml version="1.0"?><rss><channel></channel></rss>"#).unwrap();
        assert!(items.is_empty());
    }

    #[test]
    fn truncated_xml_yields_no_half_items() {
        // quick-xml терпит обрыв: незаконченный item просто не попадает в результат.
        let items = parse_rss("<rss><channel><item><title>обры").unwrap();
        assert!(
            items.is_empty(),
            "незаконченная новость не должна показываться"
        );
    }

    #[test]
    fn strip_html_handles_entities_and_whitespace() {
        assert_eq!(
            strip_html("<div><img src=\"x\"><br />Привет  &quot;мир&quot;&nbsp;!</div>"),
            "Привет \"мир\" !"
        );
        assert_eq!(strip_html(""), "");
    }

    #[test]
    fn truncate_keeps_whole_words() {
        let long = "Слово ".repeat(100);
        let out = truncate_words(&long, 40);
        assert!(out.chars().count() <= 41, "длина: {}", out.chars().count());
        assert!(out.ends_with('…'));
        assert!(!out.contains("Слов…"), "слово порвано пополам: {out}");
        assert_eq!(truncate_words("коротко", 40), "коротко");
    }

    #[test]
    fn fetch_error_is_http_variant() {
        let err = fetch("http://127.0.0.1:9/nothing").unwrap_err();
        assert!(matches!(err, FeedError::Http(_)), "получено: {err}");
    }
}
