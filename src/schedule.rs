use crate::config::LastShown;
use crate::feed::Item;

/// Появилась ли в ленте новость новее последней показанной.
pub fn is_new(item: &Item, last: Option<&LastShown>) -> bool {
    match last {
        None => true,
        Some(previous) => item.published > previous.published && item.guid != previous.guid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::Item;
    use chrono::DateTime;

    fn dt(text: &str) -> DateTime<chrono::FixedOffset> {
        DateTime::parse_from_rfc3339(text).unwrap()
    }

    fn item_at(guid: &str, published: &str) -> Item {
        Item {
            title: "Новость".into(),
            link: guid.into(),
            lead: "Лид".into(),
            guid: guid.into(),
            published: dt(published),
        }
    }

    #[test]
    fn item_is_new_only_if_newer_and_different() {
        let item = item_at("g2", "2026-11-30T10:00:00+03:00");
        assert!(is_new(&item, None));
        let older = LastShown {
            guid: "g1".into(),
            published: dt("2026-11-29T10:00:00+03:00"),
        };
        assert!(is_new(&item, Some(&older)));
        let same = LastShown {
            guid: "g2".into(),
            published: dt("2026-11-30T10:00:00+03:00"),
        };
        assert!(
            !is_new(&item, Some(&same)),
            "правка статьи не делает её новой"
        );
        let newer = LastShown {
            guid: "g3".into(),
            published: dt("2026-12-01T10:00:00+03:00"),
        };
        assert!(
            !is_new(&item, Some(&newer)),
            "старая новость не показывается"
        );
    }
}
