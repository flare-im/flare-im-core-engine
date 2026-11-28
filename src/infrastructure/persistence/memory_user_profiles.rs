use async_trait::async_trait;
use std::collections::HashMap;
use tokio::sync::RwLock;

use crate::domain::{UserProfile, UserReader, UserWriter};
use crate::error::Result;

/// 内存用户资料存储（未配置 SQLite 时由 StoreProvider 提供）
pub struct MemoryUserProfileStore {
    data: RwLock<HashMap<String, UserProfile>>,
}

impl MemoryUserProfileStore {
    pub fn new() -> Self {
        Self {
            data: RwLock::new(HashMap::new()),
        }
    }
}

impl Default for MemoryUserProfileStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl UserReader for MemoryUserProfileStore {
    async fn get(&self, user_id: &str) -> Result<Option<UserProfile>> {
        let data = self.data.read().await;
        Ok(data.get(user_id).cloned())
    }
}

#[async_trait]
impl UserWriter for MemoryUserProfileStore {
    async fn save_batch(&self, profiles: &[UserProfile]) -> Result<()> {
        let mut data = self.data.write().await;
        for p in profiles {
            data.insert(p.user_id.clone(), p.clone());
        }
        Ok(())
    }
}
