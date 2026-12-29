//! Картинки з сайту Roblox: аватари, значки ігор, образи.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures_lite::future::zip;
use image::imageops::FilterType;
use rbx_core::api::{Result, RobloxApi};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use crate::net::Net;
use crate::tasks::sleep;

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Звідки брати адреси картинок.
pub type Addresses = fn(&RobloxApi, &[i64]) -> Result<HashMap<i64, String>>;

/// Паузи перед спробами, у секундах: нову картинку Roblox малює не одразу.
const PAUSES: [u64; 3] = [0, 3, 10];

/// Готує картинку саме того розміру, у якому її видно: так вона чіткіша й займає менше пам'яті.
fn decode(data: &[u8], sides: &[u32], round: bool) -> Option<Vec<Pixels>> {
    let source = image::load_from_memory(data).ok()?;
    let at = |side: u32| {
        let mut pixels = source.resize_to_fill(side, side, FilterType::Triangle).into_rgba8();
        if round {
            let radius = side as f32 / 2.0;
            for (x, y, p) in pixels.enumerate_pixels_mut() {
                let far = (x as f32 + 0.5 - radius).hypot(y as f32 + 0.5 - radius);
                p.0[3] = (f32::from(p.0[3]) * (radius - far + 0.5).clamp(0.0, 1.0)) as u8;
            }
        }
        Pixels::clone_from_slice(pixels.as_raw(), side, side)
    };
    Some(sides.iter().map(|s| at(*s)).collect())
}

/// Завантажує картинки й віддає кожну, щойно вона готова. Без картинок усе працює так само.
pub async fn load(net: &Net, mut ids: Vec<i64>, addresses: Addresses, sides: &[u32], round: bool, show: impl Fn(i64, Vec<Image>)) {
    for pause in PAUSES {
        sleep(Duration::from_secs(pause)).await;
        let shown = RefCell::new(HashSet::new());
        for part in ids.chunks(50) {
            let part = part.to_vec();
            let Ok(urls) = net.ask(move |api| addresses(api, &part)).await else { return };
            fetch(net, urls, sides, round, |id, images| {
                shown.borrow_mut().insert(id);
                show(id, images);
            })
            .await;
        }
        ids.retain(|id| !shown.borrow().contains(id));
        if ids.is_empty() {
            return;
        }
    }
}

/// Не більше чотирьох одночасно: повільна мережа не має затримувати важливіші справи.
async fn fetch(net: &Net, urls: HashMap<i64, String>, sides: &[u32], round: bool, show: impl Fn(i64, Vec<Image>)) {
    let queue = RefCell::new(urls.into_iter());
    let lane = || async {
        loop {
            let next = queue.borrow_mut().next();
            let Some((id, url)) = next else { return };
            let sides = sides.to_vec();
            if let Some(pixels) = net.ask(move |api| decode(&api.image(&url)?, &sides, round)).await {
                show(id, pixels.into_iter().map(Image::from_rgba8).collect());
            }
        }
    };
    zip(zip(lane(), lane()), zip(lane(), lane())).await;
}
