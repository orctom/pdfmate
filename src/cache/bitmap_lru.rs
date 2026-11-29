use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct Entry {
    value: Vec<u8>,
    bytes: usize,
    dropped: Arc<AtomicUsize>,
}

pub struct BitmapLruCache<K> {
    budget_bytes: usize,
    total_bytes: usize,
    map: HashMap<K, Entry>,
    order: VecDeque<K>, // front = least recently used, back = most recently used
}

impl<K> BitmapLruCache<K>
where
    K: Eq + Hash + Clone,
{
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            total_bytes: 0,
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn put(&mut self, key: K, value: Vec<u8>, dropped: Arc<AtomicUsize>) {
        let bytes = value.len();
        if let Some(old) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
            self.remove_from_order(&key);
            // old value replaced, count as dropped
            old.dropped.fetch_add(1, Ordering::SeqCst);
        }

        self.map.insert(
            key.clone(),
            Entry {
                value,
                bytes,
                dropped,
            },
        );
        self.total_bytes += bytes;
        self.order.push_back(key);
        self.evict_if_needed();
    }

    pub fn get(&mut self, key: &K) -> Option<&Vec<u8>> {
        if self.map.contains_key(key) {
            self.touch(key);
            self.map.get(key).map(|e| &e.value)
        } else {
            None
        }
    }

    pub fn len_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    fn touch(&mut self, key: &K) {
        self.remove_from_order(key);
        self.order.push_back(key.clone());
    }

    fn remove_from_order(&mut self, key: &K) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
    }

    fn evict_if_needed(&mut self) {
        while self.total_bytes > self.budget_bytes {
            let Some(key) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.map.remove(&key) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
                entry.dropped.fetch_add(1, Ordering::SeqCst);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[test]
    fn evicts_least_recently_used_until_under_budget() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut cache = BitmapLruCache::new(10);
        cache.put("a", vec![0u8; 4], dropped.clone());
        cache.put("b", vec![0u8; 4], dropped.clone());
        cache.put("c", vec![0u8; 4], dropped.clone()); // should evict "a"
        assert!(cache.get(&"a").is_none());
        assert!(cache.get(&"b").is_some());
        assert!(cache.get(&"c").is_some());
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }
}
