use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    pub dpr: u32,
    pub label: String,
    pub source: &'static str,
}
impl Size {
    pub fn dimensions(&self) -> String {
        format!("{}x{}", self.width, self.height)
    }
    pub fn device(&self) -> &'static str {
        if self.dpr == 2 {
            "iPad Pro 11"
        } else {
            "iPhone 13"
        }
    }
    pub fn recent(&self) -> bool {
        self.dpr != 1
    }
    pub fn duo(&self) -> bool {
        self.source == "webkit"
    }
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            width: w,
            height: h,
            dpr: 1,
            label: format!("{}x{}", w, h),
            source: "range",
        }
    }
}
pub fn matrix() -> Vec<Size> {
    let mut base = BTreeMap::new();
    let mut add = |w, h| {
        base.insert((w, h), Size::new(w, h));
    };
    for (w, h) in [
        (280, 653),
        (320, 480),
        (320, 568),
        (360, 640),
        (360, 720),
        (360, 760),
        (360, 780),
        (360, 800),
        (375, 667),
        (375, 812),
        (390, 844),
        (393, 852),
        (402, 874),
        (412, 915),
        (414, 896),
        (430, 932),
        (440, 956),
        (480, 800),
        (540, 720),
        (600, 960),
        (600, 1024),
        (640, 1136),
        (720, 1280),
        (744, 1133),
        (768, 1024),
        (800, 1280),
        (810, 1080),
        (820, 1180),
        (834, 1112),
        (834, 1194),
        (912, 1368),
        (960, 1280),
        (1024, 1366),
        (1032, 1376),
        (720, 720),
        (600, 600),
        (768, 768),
        (512, 768),
        (500, 1024),
        (480, 640),
        (500, 500),
        (1024, 1024),
        (882, 944),
        (344, 882),
        (1080, 1920),
        (900, 1440),
        (900, 1600),
        (1080, 2560),
    ] {
        add(w, h);
        add(h, w);
    }
    for w in [
        320, 355, 375, 395, 520, 590, 600, 650, 680, 700, 701, 768, 820, 950, 1000, 1080, 1120,
        1366,
    ] {
        for n in [w - 1, w, w + 1] {
            add(n, (n * 135 + 50) / 100);
        }
    }
    for h in [320, 375, 389, 390, 430, 539, 540, 541] {
        for w in [
            519, 520, 521, 589, 590, 591, 667, 679, 680, 681, 699, 700, 701, 768, 812, 820, 821,
            844, 932, 1024,
        ] {
            add(w, h);
        }
    }
    for (w, h) in [
        (1440, 900),
        (1920, 1080),
        (1536, 864),
        (1280, 720),
        (2560, 1080),
        (1366, 768),
    ] {
        add(w, h);
    }
    assert_eq!(base.len(), 301);
    // 2026 年 Apple 機型與 WebKit 公開的 Safari 27.1 網頁可用範圍。
    // 來源 https://webkit.org/blog/18486/ ，每款完整參考尺寸另列。
    // 「stress」兩項僅為壓力測試。相同大小以新設定的像素倍率及裝置類型優先。
    for (label, width, height, dpr, source) in [
        ("17e-P", 390, 844, 3, "canvas"),
        ("17e-L", 844, 390, 3, "canvas"),
        ("18pro-P", 402, 874, 3, "canvas"),
        ("18pro-L", 874, 402, 3, "canvas"),
        ("18max-P", 440, 956, 3, "canvas"),
        ("18max-L", 956, 440, 3, "canvas"),
        ("air11-P", 820, 1180, 2, "canvas"),
        ("air11-L", 1180, 820, 2, "canvas"),
        ("air13-P", 1024, 1366, 2, "canvas"),
        ("air13-L", 1366, 1024, 2, "canvas"),
        ("mini-P", 756, 1158, 2, "canvas"),
        ("mini-L", 1158, 756, 2, "canvas"),
        ("cover-P", 466, 678, 3, "canvas"),
        ("cover-L", 678, 466, 3, "canvas"),
        ("fold-P", 669, 951, 3, "canvas"),
        ("fold-L", 951, 669, 3, "canvas"),
        ("extra-P", 626, 890, 3, "stress"),
        ("extra-L", 890, 626, 3, "stress"),
        ("closed-svh-P", 382, 580, 3, "webkit"),
        ("closed-lvh-P", 382, 618, 3, "webkit"),
        ("side-svh-L", 594, 368, 3, "webkit"),
        ("side-lvh-L", 594, 406, 3, "webkit"),
        ("open-svh-P", 669, 867, 3, "webkit"),
        ("open-lvh-P", 669, 902, 3, "webkit"),
        ("wide-svh-L", 951, 585, 3, "webkit"),
        ("wide-lvh-L", 951, 620, 3, "webkit"),
        ("split-svh-P", 385, 571, 3, "webkit"),
        ("split-lvh-P", 385, 609, 3, "webkit"),
    ] {
        base.insert(
            (width, height),
            Size {
                width,
                height,
                dpr,
                label: label.to_owned(),
                source,
            },
        );
    }
    let mut profiles: Vec<_> = base.into_values().collect();
    profiles.sort_by_key(|p| (p.dpr, p.width, p.height));
    profiles
}
pub fn focus_sizes() -> Vec<Size> {
    let mut v = matrix().into_iter().filter(Size::duo).collect::<Vec<_>>();
    for (label, w, h) in [("compact-P", 320, 480), ("compact-L", 568, 320)] {
        v.push(Size {
            label: label.to_owned(),
            dpr: 3,
            ..Size::new(w, h)
        })
    }
    v
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    #[test]
    fn sizes() {
        let v = matrix();
        assert_eq!(v.len(), 319);
        assert_eq!(v.iter().filter(|s| s.duo()).count(), 10);
        assert_eq!(v.iter().filter(|s| s.recent()).count(), 28);
        assert_eq!(
            v.iter()
                .map(|s| s.dimensions())
                .collect::<BTreeSet<_>>()
                .len(),
            319
        );
        assert_eq!(focus_sizes().len(), 12);
        let mut ratios = BTreeSet::new();
        for s in &v {
            let (mut x, mut y) = (s.width, s.height);
            while y > 0 {
                (x, y) = (y, x % y)
            }
            ratios.insert((s.width / x, s.height / x));
        }
        assert_eq!(ratios.len(), 274);
    }
}
