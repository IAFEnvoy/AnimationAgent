//! Export, storyboard and MCP jobs may overlap. Share only the default device and
//! queue, never render targets, per-project caches or the interactive swapchain.
use super::{Result, g};
use std::sync::{Arc, Mutex, Weak};

pub(super) struct Context {
    pub device: g::Device,
    pub queue: g::Queue,
}

pub(super) fn acquire() -> Result<Arc<Context>> {
    static LIVE: Mutex<Weak<Context>> = Mutex::new(Weak::new());
    let mut slot = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(context) = slot.upgrade() {
        return Ok(context);
    }
    let (_guard, instance) = super::offscreen_instance();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let context = Arc::new(Context { device, queue });
    // A weak slot allows the last background job to release its GPU memory.
    *slot = Arc::downgrade(&context);
    Ok(context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Renderer;
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn overlapping_jobs_keep_targets_and_pixels_isolated() -> Result<()> {
        let anchor = acquire()?;
        let jobs = [
            (81, 144, "#ff0000", [255, 0, 0, 255]),
            (97, 55, "#00ff00", [0, 255, 0, 255]),
            (320, 180, "#0000ff", [0, 0, 255, 255]),
        ];
        std::thread::scope(|scope| {
            let mut threads = vec![];
            for (w, h, color, expected) in jobs {
                let anchor = &anchor;
                threads.push(scope.spawn(move || -> Result<()> {
                    let scene=json!({"setup":{"camera":{"x":50,"y":50,"width":100,"height":100},"objects":[{"id":"bg","type":"prop","x":50,"y":50,"width":100,"height":100,"color":color}]}});
                    for _ in 0..2 {
                        let mut r=Renderer::headless(w,h)?;
                        assert!(Arc::ptr_eq(anchor,r.offscreen.as_ref().unwrap()));
                        for time in [0.,240.,80.] {
                            r.draw_scene(Path::new("."),&json!({}),&scene,time,false);
                            let bytes=r.pixels()?;
                            assert_eq!(bytes.len(),(w*h*4) as usize);
                            let i=((h/2*w+w/2)*4) as usize;
                            assert_eq!(bytes[i..i+4],expected);
                        }
                    }
                    Ok(())
                }));
            }
            for t in threads {
                t.join().unwrap()?;
            }
            Ok(())
        })
    }
}
