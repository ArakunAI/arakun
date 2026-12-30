//! Whether the connection to the internet is one the user pays for by the amount, such
//! as a phone's hotspot. Large downloads then ask first (`crate::update`). A system that
//! does not say counts as not metered. Blocking, for a few seconds at most.

#[cfg(any(target_os = "macos", target_os = "linux"))]
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

pub fn metered() -> bool {
    imp::metered().unwrap_or(false)
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::sync::mpsc;

    use block2::{Block, RcBlock};

    type Object = *mut c_void;

    // <Network/path_monitor.h>, <Network/path.h> and <dispatch/queue.h>.
    #[link(name = "Network", kind = "framework")]
    unsafe extern "C" {
        fn nw_path_monitor_create() -> Object;
        fn nw_path_monitor_set_queue(monitor: Object, queue: Object);
        fn nw_path_monitor_set_update_handler(monitor: Object, handler: &Block<dyn Fn(Object)>);
        fn nw_path_monitor_start(monitor: Object);
        fn nw_path_monitor_cancel(monitor: Object);
        fn nw_path_is_expensive(path: Object) -> bool;
        fn nw_path_is_constrained(path: Object) -> bool;
        fn nw_release(object: Object);
        fn dispatch_get_global_queue(identifier: isize, flags: usize) -> Object;
    }

    /// A hotspot or cellular link is "expensive"; Low Data Mode makes one "constrained".
    pub fn metered() -> Option<bool> {
        let (tx, rx) = mpsc::channel();
        let handler = RcBlock::new(move |path: Object| {
            // SAFETY: the monitor passes a path that is valid for this call.
            let metered = unsafe { nw_path_is_expensive(path) || nw_path_is_constrained(path) };
            let _ = tx.send(metered);
        });
        // SAFETY: the monitor is created here, used in the order the header asks for, and
        // released once. It copies the block, which owns all it uses, and keeps its own
        // reference to itself until it is cancelled. A global queue lives forever.
        unsafe {
            let monitor = nw_path_monitor_create();
            if monitor.is_null() {
                return None;
            }
            nw_path_monitor_set_queue(monitor, dispatch_get_global_queue(0, 0));
            nw_path_monitor_set_update_handler(monitor, &handler);
            // The first update, with the path as it is, comes right away.
            nw_path_monitor_start(monitor);
            let metered = rx.recv_timeout(super::TIMEOUT).ok();
            nw_path_monitor_cancel(monitor);
            nw_release(monitor);
            metered
        }
    }
}

#[cfg(windows)]
mod imp {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};

    /// "Metered connection" in Windows' network settings, or a mobile plan's own limit.
    pub fn metered() -> Option<bool> {
        let cost = NetworkInformation::GetInternetConnectionProfile()
            .and_then(|profile| profile.GetConnectionCost())
            .and_then(|cost| cost.NetworkCostType())
            .ok()?;
        Some(cost == NetworkCostType::Fixed || cost == NetworkCostType::Variable)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    /// NetworkManager's `Metered`: yes (1) and guessed yes (3), such as a phone's hotspot.
    pub fn metered() -> Option<bool> {
        let bus = zbus::blocking::connection::Builder::system()
            .ok()?
            .method_timeout(super::TIMEOUT)
            .build()
            .ok()?;
        let reply = bus
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                "/org/freedesktop/NetworkManager",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.NetworkManager", "Metered"),
            )
            .ok()?;
        let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
        let metered = u32::try_from(value).ok()?;
        Some(matches!(metered, 1 | 3))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod imp {
    pub fn metered() -> Option<bool> {
        None
    }
}

#[cfg(test)]
mod tests {
    /// The answer depends on the machine; that there is one, and in time, does not.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_says_whether_the_connection_is_metered() {
        assert!(super::imp::metered().is_some());
    }
}
