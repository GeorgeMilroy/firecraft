//! The store's adapters for the engine: the folder and keychain of this build
//! ([`StoreSetup`]), made only when a command needs them (LOC-017).

use std::sync::Arc;

use firecraft_engine::{Fencing, StorePorts, StoreSource};
use firecraft_model::Error;
use firecraft_platform_native::{OsRandom, StoreSetup};
use firecraft_ports::{BoxFuture, InstanceGuard, InstanceLock, KeyProtector, KvStore, Logger};

/// The desktop store as the engine opens it.
struct DesktopStore {
    setup: StoreSetup,
    logger: Logger,
}

impl StoreSource for DesktopStore {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        let lock = self.setup.instance_lock(self.logger.clone());
        Box::pin(async move { lock?.try_acquire().await })
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        let open = self.setup.open_kv(self.logger.clone());
        Box::pin(async move { Ok(Arc::new(open.await?) as Arc<dyn KvStore>) })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        self.setup.key_protector(Arc::new(OsRandom))
    }
}

/// The store's ports for this build. Nothing is opened, read or created here.
pub fn ports(logger: Logger) -> StorePorts {
    StorePorts {
        source: Arc::new(DesktopStore {
            setup: StoreSetup::for_this_build(),
            logger,
        }),
        random: Arc::new(OsRandom),
        fencing: Fencing::Exclusive,
    }
}
