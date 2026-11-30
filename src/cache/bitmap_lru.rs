use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct Entry<V> {
    value: V,
    bytes: usize,
    dropped: Option<Arc<AtomicUsize>>,
}

pub struct BitmapLruCache<K, V> {
    budget_bytes: usize,
    total_bytes: usize,
    map: HashMap<K, Entry<V>>,
    order: VecDeque<K>, // front = least recently used, back = most recently used
}

impl<K, V> BitmapLruCache<K, V>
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

    pub fn put(&mut self, key: K, value: V, bytes: usize) -> Vec<(K, V)> {
        self.put_with_drop(key, value, bytes, None)
    }

    pub fn put_with_drop(
        &mut self,
        key: K,
        value: V,
        bytes: usize,
        dropped: Option<Arc<AtomicUsize>>,
    ) -> Vec<(K, V)> {
        let mut evicted = Vec::new();
        if let Some(old) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
            self.remove_from_order(&key);
            if let Some(d) = &old.dropped {
                d.fetch_add(1, Ordering::SeqCst);
            }
            evicted.push((key.clone(), old.value));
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
        evicted.extend(self.evict_if_needed());
        evicted
    }

    pub fn get(&mut self, key: &K) -> Option<&V> {
        if self.map.contains_key(key) {
            self.touch(key);
            self.map.get(key).map(|e| &e.value)
        } else {
            None
        }
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        if self.map.contains_key(key) {
            self.touch(key);
            self.map.get_mut(key).map(|e| &mut e.value)
        } else {
            None
        }
    }

    pub fn contains(&self, key: &K) -> bool {
        self.map.contains_key(key)
    }

    pub fn peek(&self, key: &K) -> Option<&V> {
        self.map.get(key).map(|e| &e.value)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.map.iter().map(|(k, e)| (k, &e.value))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        self.map.iter_mut().map(|(k, e)| (k, &mut e.value))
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

    fn evict_if_needed(&mut self) -> Vec<(K, V)> {
        let mut evicted = Vec::new();
        while self.total_bytes > self.budget_bytes {
            let Some(key) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.map.remove(&key) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
                if let Some(d) = &entry.dropped {
                    d.fetch_add(1, Ordering::SeqCst);
                }
                evicted.push((key, entry.value));
            }
        }
        evicted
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
        let mut cache: BitmapLruCache<&str, Vec<u8>> = BitmapLruCache::new(10);
        cache.put_with_drop("a", vec![0u8; 4], 4, Some(dropped.clone()));
        cache.put_with_drop("b", vec![0u8; 4], 4, Some(dropped.clone()));
        cache.put_with_drop("c", vec![0u8; 4], 4, Some(dropped.clone())); // should evict "a"
        assert!(cache.get(&"a").is_none());
        assert!(cache.get(&"b").is_some());
        assert!(cache.get(&"c").is_some());
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn returns_evicted_entries_for_cleanup_and_allows_reinsert() {
        #[derive(Debug)]
        struct Tex(Arc<AtomicUsize>);
        impl Drop for Tex {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        let drops = Arc::new(AtomicUsize::new(0));
        let mut cache: BitmapLruCache<&str, Tex> = BitmapLruCache::new(4);
        let evicted = cache.put("a", Tex(drops.clone()), 4);
        assert!(evicted.is_empty());
        let evicted = cache.put("b", Tex(drops.clone()), 4);
        assert_eq!(evicted.len(), 1);
        assert_eq!(evicted[0].0, "a");
        drop(evicted); // caller releases texture/entry
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        let evicted = cache.put("a", Tex(drops.clone()), 4);
        assert_eq!(evicted.len(), 1);
        assert_eq!(evicted[0].0, "b");
        drop(evicted);
        assert!(cache.get(&"a").is_some());
    }
}
