use std::num::NonZeroUsize;
use std::sync::Mutex;

use lru::LruCache;

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct CacheKey {
    text: String,
    source_lang: String,
    target_lang: String,
    provider: String,
}

/// Thread-safe LRU cache to avoid re-translating unchanged screen text or repeated phrases.
pub struct TranslationCache {
    inner: Mutex<LruCache<CacheKey, String>>,
}

impl TranslationCache {
    pub fn new(capacity: usize) -> Self {
        let cap = NonZeroUsize::new(capacity.max(1)).expect("non-zero capacity");
        Self {
            inner: Mutex::new(LruCache::new(cap)),
        }
    }

    pub fn get(
        &self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        provider: &str,
    ) -> Option<String> {
        let key = CacheKey {
            text: text.trim().to_string(),
            source_lang: source_lang.to_string(),
            target_lang: target_lang.to_string(),
            provider: provider.to_string(),
        };
        self.inner.lock().ok()?.get(&key).cloned()
    }

    pub fn put(
        &self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        provider: &str,
        translation: String,
    ) {
        let key = CacheKey {
            text: text.trim().to_string(),
            source_lang: source_lang.to_string(),
            target_lang: target_lang.to_string(),
            provider: provider.to_string(),
        };
        if let Ok(mut guard) = self.inner.lock() {
            guard.put(key, translation);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear();
        }
    }
}
