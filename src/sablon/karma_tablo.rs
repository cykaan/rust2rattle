#[cfg(feature = "rattle")]
mod control {
    use core::fmt;

    #[derive(Copy, Clone, PartialEq, Eq)]
    pub(crate) struct Tag(u8);
    impl Tag {
        pub(crate) const EMPTY: Tag = Tag(0b1111_1111);
        pub(crate) const DELETED: Tag = Tag(0b1000_0000);

        #[inline]
        pub(crate) const fn full(hash: u64) -> Tag {
            Tag(((hash >> 57) & 0x7f) as u8)
        }
    }
    impl fmt::Debug for Tag {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_tuple("Tag").field(&self.0).finish()
        }
    }
}

/// rust2rattle: ham bellek tablosunun güvenli karşılığı. Kova sayısı, kapasite ve etiketler özgün tablodaki gibidir;
/// elemanlar `Vec<Option<T>>` içinde durur, arama ardışık kovalara bakar. Kova bir işaretçi değil sıra numarasıdır.
#[cfg(feature = "rattle")]
#[allow(dead_code)]
mod raw {
    use crate::TryReserveError;
    use crate::alloc::{Allocator, Global};
    use crate::control::Tag;
    use core::alloc::Layout;
    use core::iter::FusedIterator;
    use core::marker::PhantomData;
    use core::mem;
    use stdalloc::vec::Vec;

    const WIDTH: usize = 8;

    fn capacity_to_buckets(cap: usize, size: usize) -> Option<usize> {
        if cap < 15 {
            let cap = cap.max(if size <= 1 { 7 } else { 3 });
            return Some(if cap < 4 {
                4
            } else if cap < 8 {
                8
            } else {
                16
            });
        }
        (cap.checked_mul(8)? / 7).checked_next_power_of_two()
    }

    fn buckets_to_capacity(buckets: usize) -> usize {
        if buckets == 0 {
            0
        } else if buckets <= 8 {
            buckets - 1
        } else {
            buckets / 8 * 7
        }
    }

    pub(crate) fn prev_pow2(z: usize) -> usize {
        let shift = mem::size_of::<usize>() * 8 - 1;
        1 << (shift - (z.leading_zeros() as usize))
    }

    pub(crate) struct Bucket<T> {
        index: usize,
        marker: PhantomData<T>,
    }
    impl<T> Bucket<T> {
        fn new(index: usize) -> Self {
            Bucket { index, marker: PhantomData }
        }
    }
    impl<T> Clone for Bucket<T> {
        fn clone(&self) -> Self {
            Bucket::new(self.index)
        }
    }

    /// Paylaşılan eleman; `Bucket::as_ref`'in yerine.
    pub(crate) struct Shared<'a, T>(&'a T);
    impl<'a, T> Shared<'a, T> {
        #[inline]
        pub(crate) fn as_ref(self) -> &'a T {
            self.0
        }
    }
    /// Tekil eleman; `Bucket::as_mut`'un yerine.
    pub(crate) struct Unique<'a, T>(&'a mut T);
    impl<'a, T> Unique<'a, T> {
        #[inline]
        pub(crate) fn as_mut(self) -> &'a mut T {
            self.0
        }
    }

    pub(crate) struct RawTable<T, A: Allocator = Global> {
        tags: Vec<Tag>,
        slots: Vec<Option<T>>,
        items: usize,
        growth_left: usize,
        alloc: A,
    }

    impl<T> RawTable<T, Global> {
        #[inline]
        pub(crate) const fn new() -> Self {
            Self::new_in(Global)
        }

        pub(crate) fn with_capacity(capacity: usize) -> Self {
            Self::with_capacity_in(capacity, Global)
        }
    }

    impl<T, A: Allocator> RawTable<T, A> {
        #[inline]
        pub(crate) const fn new_in(alloc: A) -> Self {
            RawTable { tags: Vec::new(), slots: Vec::new(), items: 0, growth_left: 0, alloc }
        }

        pub(crate) fn with_capacity_in(capacity: usize, alloc: A) -> Self {
            let mut table = Self::new_in(alloc);
            if capacity > 0 {
                let Some(buckets) = capacity_to_buckets(capacity, mem::size_of::<T>()) else {
                    panic!("Hash table capacity overflow")
                };
                table.empty_with(buckets);
            }
            table
        }

        /// Boş tabloyu bu kadar kovayla başlatır.
        fn empty_with(&mut self, buckets: usize) {
            let mut tags = Vec::with_capacity(buckets);
            let mut slots = Vec::with_capacity(buckets);
            for _ in 0..buckets {
                tags.push(Tag::EMPTY);
                slots.push(None);
            }
            self.tags = tags;
            self.slots = slots;
            self.items = 0;
            self.growth_left = buckets_to_capacity(buckets);
        }

        #[inline]
        pub(crate) fn allocator(&self) -> &A {
            &self.alloc
        }

        pub(crate) fn allocation_size(&self) -> usize {
            self.slots.len() * (mem::size_of::<Option<T>>() + 1)
        }

        #[inline]
        pub(crate) fn bucket_index(&self, bucket: &Bucket<T>) -> usize {
            bucket.index
        }

        #[inline]
        pub(crate) fn bucket(&self, index: usize) -> Bucket<T> {
            Bucket::new(index)
        }

        pub(crate) fn at(&self, bucket: &Bucket<T>) -> &T {
            match self.slots[bucket.index].as_ref() {
                Some(value) => value,
                None => panic!("empty bucket"),
            }
        }

        pub(crate) fn at_mut(&mut self, bucket: &Bucket<T>) -> &mut T {
            match self.slots[bucket.index].as_mut() {
                Some(value) => value,
                None => panic!("empty bucket"),
            }
        }

        fn mask(&self) -> usize {
            self.tags.len() - 1
        }

        #[allow(clippy::cast_possible_truncation)]
        fn start_of(&self, hash: u64) -> usize {
            hash as usize & self.mask()
        }

        /// Elemanı çıkarır; arkasındaki kova boşsa bu kova da boşalır, değilse aramaların durmaması için silinmiş kalır.
        fn take(&mut self, index: usize) -> (T, Tag) {
            let old = self.tags[index];
            let next = (index + 1) & self.mask();
            if self.tags[next] == Tag::EMPTY {
                self.tags[index] = Tag::EMPTY;
                self.growth_left += 1;
            } else {
                self.tags[index] = Tag::DELETED;
            }
            self.items -= 1;
            match self.slots[index].take() {
                Some(value) => (value, old),
                None => panic!("empty bucket"),
            }
        }

        fn put(&mut self, index: usize, tag: Tag, value: T) {
            if self.tags[index] == Tag::EMPTY {
                self.growth_left -= 1;
            }
            self.tags[index] = tag;
            self.slots[index] = Some(value);
            self.items += 1;
        }

        pub(crate) fn erase(&mut self, item: Bucket<T>) {
            self.take(item.index);
        }

        pub(crate) fn remove(&mut self, item: Bucket<T>) -> (T, usize) {
            (self.take(item.index).0, item.index)
        }

        pub(crate) fn remove_tagged(&mut self, item: Bucket<T>) -> (T, usize, Tag) {
            let (value, tag) = self.take(item.index);
            (value, item.index, tag)
        }

        pub(crate) fn remove_entry(&mut self, hash: u64, eq: impl FnMut(&T) -> bool) -> Option<T> {
            match self.find(hash, eq) {
                Some(bucket) => Some(self.remove(bucket).0),
                None => None,
            }
        }

        pub(crate) fn clear(&mut self) {
            for index in 0..self.slots.len() {
                self.tags[index] = Tag::EMPTY;
                self.slots[index] = None;
            }
            self.items = 0;
            self.growth_left = buckets_to_capacity(self.slots.len());
        }

        pub(crate) fn shrink_to(&mut self, min_size: usize, hasher: impl Fn(&T) -> u64) {
            let min_size = usize::max(self.items, min_size);
            if min_size == 0 {
                self.empty_with(0);
                return;
            }
            let Some(buckets) = capacity_to_buckets(min_size, mem::size_of::<T>()) else {
                return;
            };
            if buckets < self.slots.len() {
                self.rebuild(buckets, &hasher);
            }
        }

        /// Elemanları yeni bir tabloya taşır.
        fn rebuild(&mut self, buckets: usize, hasher: &impl Fn(&T) -> u64) {
            let old = mem::take(&mut self.slots);
            self.empty_with(buckets);
            for slot in old {
                if let Some(value) = slot {
                    let hash = hasher(&value);
                    let index = self.insert_index(hash);
                    self.put(index, Tag::full(hash), value);
                }
            }
        }

        /// `additional` eleman için gereken kova sayısı; yer varsa `None`.
        fn needed(&self, additional: usize) -> Result<Option<usize>, TryReserveError> {
            if additional <= self.growth_left {
                return Ok(None);
            }
            let Some(items) = self.items.checked_add(additional) else {
                return Err(TryReserveError::CapacityOverflow);
            };
            let full = buckets_to_capacity(self.slots.len());
            if items <= full / 2 {
                return Ok(Some(self.slots.len()));
            }
            match capacity_to_buckets(usize::max(items, full + 1), mem::size_of::<T>()) {
                Some(buckets) => Ok(Some(buckets)),
                None => Err(TryReserveError::CapacityOverflow),
            }
        }

        pub(crate) fn reserve(&mut self, additional: usize, hasher: impl Fn(&T) -> u64) {
            match self.needed(additional) {
                Ok(None) => {}
                Ok(Some(buckets)) => self.rebuild(buckets, &hasher),
                Err(_) => panic!("Hash table capacity overflow"),
            }
        }

        pub(crate) fn try_reserve(
            &mut self,
            additional: usize,
            hasher: impl Fn(&T) -> u64,
        ) -> Result<(), TryReserveError> {
            let Some(buckets) = self.needed(additional)? else {
                return Ok(());
            };
            let Ok(layout) = Layout::array::<Option<T>>(buckets) else {
                return Err(TryReserveError::CapacityOverflow);
            };
            // Yer gerçekten ayrılabiliyor mu: tablo ancak ondan sonra kurulur.
            let mut room: Vec<Option<T>> = Vec::new();
            if room.try_reserve(buckets).is_err() {
                return Err(TryReserveError::AllocError { layout });
            }
            drop(room);
            self.rebuild(buckets, &hasher);
            Ok(())
        }

        /// Bu özetin konacağı ilk boş ya da silinmiş kova. Tabloda hep en az bir boş kova vardır.
        fn insert_index(&self, hash: u64) -> usize {
            let mask = self.mask();
            let mut index = self.start_of(hash);
            for _ in 0..=mask {
                if self.tags[index] == Tag::EMPTY || self.tags[index] == Tag::DELETED {
                    return index;
                }
                index = (index + 1) & mask;
            }
            panic!("no empty bucket")
        }

        pub(crate) fn insert(&mut self, hash: u64, value: T, hasher: impl Fn(&T) -> u64) -> Bucket<T> {
            if self.slots.is_empty() {
                self.reserve(1, &hasher);
            }
            let mut index = self.insert_index(hash);
            if self.growth_left == 0 && self.tags[index] == Tag::EMPTY {
                self.reserve(1, &hasher);
                index = self.insert_index(hash);
            }
            self.insert_at_index(hash, index, value)
        }

        pub(crate) fn insert_entry(&mut self, hash: u64, value: T, hasher: impl Fn(&T) -> u64) -> &mut T {
            let bucket = self.insert(hash, value, hasher);
            self.at_mut(&bucket)
        }

        pub(crate) fn insert_at_index(&mut self, hash: u64, index: usize, value: T) -> Bucket<T> {
            self.insert_tagged_at_index(Tag::full(hash), index, value)
        }

        pub(crate) fn insert_tagged_at_index(&mut self, tag: Tag, index: usize, value: T) -> Bucket<T> {
            self.put(index, tag, value);
            Bucket::new(index)
        }

        pub(crate) fn replace_bucket_with<F>(&mut self, bucket: Bucket<T>, f: F) -> Option<Tag>
        where
            F: FnOnce(T) -> Option<T>,
        {
            let (value, tag) = self.take(bucket.index);
            match f(value) {
                Some(new) => {
                    self.put(bucket.index, tag, new);
                    None
                }
                None => Some(tag),
            }
        }

        pub(crate) fn find_or_find_insert_index(
            &mut self,
            hash: u64,
            eq: impl FnMut(&T) -> bool,
            hasher: impl Fn(&T) -> u64,
        ) -> Result<Bucket<T>, usize> {
            self.reserve(1, hasher);
            match self.find(hash, eq) {
                Some(bucket) => Ok(bucket),
                None => Err(self.insert_index(hash)),
            }
        }

        pub(crate) fn find(&self, hash: u64, mut eq: impl FnMut(&T) -> bool) -> Option<Bucket<T>> {
            if self.items == 0 {
                return None;
            }
            let tag = Tag::full(hash);
            let mask = self.mask();
            let mut index = self.start_of(hash);
            for _ in 0..=mask {
                let found = self.tags[index];
                if found == Tag::EMPTY {
                    return None;
                }
                if found == tag {
                    if let Some(value) = self.slots[index].as_ref() {
                        if eq(value) {
                            return Some(Bucket::new(index));
                        }
                    }
                }
                index = (index + 1) & mask;
            }
            None
        }

        #[inline]
        pub(crate) fn get(&self, hash: u64, eq: impl FnMut(&T) -> bool) -> Option<&T> {
            match self.find(hash, eq) {
                Some(bucket) => Some(self.at(&bucket)),
                None => None,
            }
        }

        #[inline]
        pub(crate) fn get_mut(&mut self, hash: u64, eq: impl FnMut(&T) -> bool) -> Option<&mut T> {
            match self.find(hash, eq) {
                Some(bucket) => Some(self.at_mut(&bucket)),
                None => None,
            }
        }

        pub(crate) fn get_bucket(&self, index: usize) -> Option<&T> {
            if index < self.slots.len() { self.slots[index].as_ref() } else { None }
        }

        pub(crate) fn get_bucket_mut(&mut self, index: usize) -> Option<&mut T> {
            if index < self.slots.len() { self.slots[index].as_mut() } else { None }
        }

        pub(crate) fn checked_bucket(&self, index: usize) -> Option<Bucket<T>> {
            if self.get_bucket(index).is_some() { Some(Bucket::new(index)) } else { None }
        }

        pub(crate) fn get_disjoint_mut<const N: usize>(
            &mut self,
            hashes: [u64; N],
            mut eq: impl FnMut(usize, &T) -> bool,
        ) -> [Option<&'_ mut T>; N] {
            let mut places = [usize::MAX; N];
            for i in 0..N {
                if let Some(bucket) = self.find(hashes[i], |value| eq(i, value)) {
                    for j in 0..i {
                        assert!(places[j] != bucket.index, "duplicate keys found");
                    }
                    places[i] = bucket.index;
                }
            }
            let mut out: [Option<&mut T>; N] = core::array::from_fn(|_| None);
            // Kovalar küçükten büyüğe, her biri kalan dilimden ayrılarak.
            let mut rest = &mut self.slots[..];
            let mut passed = 0;
            for _ in 0..N {
                let mut next = N;
                for i in 0..N {
                    if places[i] != usize::MAX && (next == N || places[i] < places[next]) {
                        next = i;
                    }
                }
                if next == N {
                    break;
                }
                let (_, tail) = mem::take(&mut rest).split_at_mut(places[next] - passed);
                passed = places[next] + 1;
                places[next] = usize::MAX;
                if let Some((slot, tail)) = tail.split_first_mut() {
                    out[next] = slot.as_mut();
                    rest = tail;
                }
            }
            out
        }

        pub(crate) fn get_disjoint_unchecked_mut<const N: usize>(
            &mut self,
            hashes: [u64; N],
            eq: impl FnMut(usize, &T) -> bool,
        ) -> [Option<&'_ mut T>; N] {
            self.get_disjoint_mut(hashes, eq)
        }

        #[inline]
        pub(crate) fn capacity(&self) -> usize {
            self.items + self.growth_left
        }

        #[inline]
        pub(crate) fn len(&self) -> usize {
            self.items
        }

        #[inline]
        pub(crate) fn is_empty(&self) -> bool {
            self.items == 0
        }

        /// Yer ayrılmamış tablo, özgündeki gibi tek kovalı sayılır.
        pub(crate) fn num_buckets(&self) -> usize {
            usize::max(self.slots.len(), 1)
        }

        pub(crate) fn iter(&self) -> RawIter<'_, T> {
            RawIter { iter: RawIterRange { slots: &self.slots[..] }, items: self.items }
        }

        pub(crate) fn iter_mut(&mut self) -> RawIterMut<'_, T> {
            RawIterMut { items: self.items, slots: &mut self.slots[..] }
        }

        pub(crate) fn iter_hash(&self, hash: u64) -> RawIterHash<'_, T> {
            RawIterHash { inner: self.iter_hash_buckets(hash), slots: &self.slots[..] }
        }

        pub(crate) fn iter_hash_mut(&mut self, hash: u64) -> RawIterHashMut<'_, T> {
            let tag = Tag::full(hash);
            if self.items == 0 {
                return RawIterHashMut { tag, tags: &[], slots: &mut [], later_tags: &[], later_slots: &mut [] };
            }
            let start = self.start_of(hash);
            let (later_tags, tags) = self.tags[..].split_at(start);
            let (later_slots, slots) = self.slots[..].split_at_mut(start);
            RawIterHashMut { tag, tags, slots, later_tags, later_slots }
        }

        pub(crate) fn iter_hash_buckets(&self, hash: u64) -> RawIterHashIndices<'_> {
            let tag = Tag::full(hash);
            if self.items == 0 {
                return RawIterHashIndices { tag, tags: &[], index: 0, left: 0 };
            }
            RawIterHashIndices { tag, tags: &self.tags[..], index: self.start_of(hash), left: self.tags.len() }
        }

        pub(crate) fn full_buckets_indices(&self) -> FullBucketsIndices<'_> {
            FullBucketsIndices { tags: &self.tags[..], index: 0, items: self.items }
        }

        pub(crate) fn retain(&mut self, mut keep: impl FnMut(&mut T) -> bool) {
            for index in 0..self.slots.len() {
                let gone = match self.slots[index].as_mut() {
                    Some(value) => !keep(value),
                    None => false,
                };
                if gone {
                    self.take(index);
                }
            }
        }

        /// `RawExtractIf`'in başlangıcı.
        pub(crate) fn start(&self) -> Position {
            Position { index: 0, items: self.items }
        }

        /// Elemanlar hemen dışarı alınır, tablo aynı kapasiteyle boş kalır (`Drain` unutulsa bile).
        pub(crate) fn drain(&mut self) -> RawDrain<'_, T, A> {
            let at = self.start();
            let slots = mem::take(&mut self.slots);
            self.empty_with(slots.len());
            RawDrain { inner: RawIntoIter { at, slots, marker: PhantomData }, marker: PhantomData }
        }
    }

    impl<T: Clone, A: Allocator + Clone> Clone for RawTable<T, A> {
        fn clone(&self) -> Self {
            RawTable {
                tags: self.tags.clone(),
                slots: self.slots.clone(),
                items: self.items,
                growth_left: self.growth_left,
                alloc: self.alloc.clone(),
            }
        }
    }

    impl<T, A: Allocator + Default> Default for RawTable<T, A> {
        fn default() -> Self {
            Self::new_in(Default::default())
        }
    }

    impl<T, A: Allocator> IntoIterator for RawTable<T, A> {
        type Item = T;
        type IntoIter = RawIntoIter<T, A>;

        fn into_iter(self) -> RawIntoIter<T, A> {
            let at = self.start();
            RawIntoIter { at, slots: self.slots, marker: PhantomData }
        }
    }

    /// Sırayla gezilen kovalarda gelinen yer ve kalan eleman sayısı.
    #[derive(Clone)]
    pub(crate) struct Position {
        index: usize,
        items: usize,
    }
    impl Position {
        #[inline]
        pub(crate) fn size_hint(&self) -> (usize, Option<usize>) {
            (self.items, Some(self.items))
        }
    }

    pub(crate) struct RawIterRange<'a, T> {
        slots: &'a [Option<T>],
    }
    impl<T> Clone for RawIterRange<'_, T> {
        fn clone(&self) -> Self {
            RawIterRange { slots: self.slots }
        }
    }
    impl<'a, T> Iterator for RawIterRange<'a, T> {
        type Item = Shared<'a, T>;

        fn next(&mut self) -> Option<Shared<'a, T>> {
            while let Some((slot, rest)) = self.slots.split_first() {
                self.slots = rest;
                if let Some(value) = slot.as_ref() {
                    return Some(Shared(value));
                }
            }
            None
        }
    }

    pub(crate) struct RawIter<'a, T> {
        pub(crate) iter: RawIterRange<'a, T>,
        items: usize,
    }
    impl<T> Clone for RawIter<'_, T> {
        fn clone(&self) -> Self {
            RawIter { iter: self.iter.clone(), items: self.items }
        }
    }
    impl<T> Default for RawIter<'_, T> {
        fn default() -> Self {
            RawIter { iter: RawIterRange { slots: &[] }, items: 0 }
        }
    }
    impl<'a, T> Iterator for RawIter<'a, T> {
        type Item = Shared<'a, T>;

        fn next(&mut self) -> Option<Shared<'a, T>> {
            if self.items == 0 {
                return None;
            }
            self.items -= 1;
            self.iter.next()
        }

        fn size_hint(&self) -> (usize, Option<usize>) {
            (self.items, Some(self.items))
        }
    }
    impl<T> ExactSizeIterator for RawIter<'_, T> {}
    impl<T> FusedIterator for RawIter<'_, T> {}

    pub(crate) struct RawIterMut<'a, T> {
        slots: &'a mut [Option<T>],
        items: usize,
    }
    impl<T> RawIterMut<'_, T> {
        pub(crate) fn iter(&self) -> RawIter<'_, T> {
            RawIter { iter: RawIterRange { slots: &self.slots[..] }, items: self.items }
        }
    }
    impl<T> Default for RawIterMut<'_, T> {
        fn default() -> Self {
            RawIterMut { slots: &mut [], items: 0 }
        }
    }
    impl<'a, T> Iterator for RawIterMut<'a, T> {
        type Item = Unique<'a, T>;

        fn next(&mut self) -> Option<Unique<'a, T>> {
            while let Some((slot, rest)) = mem::take(&mut self.slots).split_first_mut() {
                self.slots = rest;
                if let Some(value) = slot.as_mut() {
                    self.items -= 1;
                    return Some(Unique(value));
                }
            }
            None
        }

        fn size_hint(&self) -> (usize, Option<usize>) {
            (self.items, Some(self.items))
        }
    }
    impl<T> ExactSizeIterator for RawIterMut<'_, T> {}
    impl<T> FusedIterator for RawIterMut<'_, T> {}

    #[derive(Clone)]
    pub(crate) struct FullBucketsIndices<'a> {
        tags: &'a [Tag],
        index: usize,
        items: usize,
    }
    impl Default for FullBucketsIndices<'_> {
        fn default() -> Self {
            FullBucketsIndices { tags: &[], index: 0, items: 0 }
        }
    }
    impl Iterator for FullBucketsIndices<'_> {
        type Item = usize;

        fn next(&mut self) -> Option<usize> {
            while self.index < self.tags.len() {
                let index = self.index;
                self.index += 1;
                if self.tags[index] != Tag::EMPTY && self.tags[index] != Tag::DELETED {
                    self.items -= 1;
                    return Some(index);
                }
            }
            None
        }

        fn size_hint(&self) -> (usize, Option<usize>) {
            (self.items, Some(self.items))
        }
    }
    impl ExactSizeIterator for FullBucketsIndices<'_> {}
    impl FusedIterator for FullBucketsIndices<'_> {}

    #[derive(Clone)]
    pub(crate) struct RawIterHashIndices<'a> {
        tag: Tag,
        tags: &'a [Tag],
        index: usize,
        left: usize,
    }
    impl Default for RawIterHashIndices<'_> {
        fn default() -> Self {
            RawIterHashIndices { tag: Tag::EMPTY, tags: &[], index: 0, left: 0 }
        }
    }
    impl Iterator for RawIterHashIndices<'_> {
        type Item = usize;

        fn next(&mut self) -> Option<usize> {
            while self.left > 0 {
                let index = self.index;
                if self.tags[index] == Tag::EMPTY {
                    self.left = 0;
                    return None;
                }
                self.left -= 1;
                self.index = if index + 1 == self.tags.len() { 0 } else { index + 1 };
                if self.tags[index] == self.tag {
                    return Some(index);
                }
            }
            None
        }
    }

    pub(crate) struct RawIterHash<'a, T> {
        inner: RawIterHashIndices<'a>,
        slots: &'a [Option<T>],
    }
    impl<T> Clone for RawIterHash<'_, T> {
        fn clone(&self) -> Self {
            RawIterHash { inner: self.inner.clone(), slots: self.slots }
        }
    }
    impl<T> Default for RawIterHash<'_, T> {
        fn default() -> Self {
            RawIterHash { inner: Default::default(), slots: &[] }
        }
    }
    impl<'a, T> Iterator for RawIterHash<'a, T> {
        type Item = Shared<'a, T>;

        fn next(&mut self) -> Option<Shared<'a, T>> {
            while let Some(index) = self.inner.next() {
                if let Some(value) = self.slots[index].as_ref() {
                    return Some(Shared(value));
                }
            }
            None
        }
    }

    /// Aramanın başladığı kovadan sona, sonra baştan oraya: iki ayrı dilim.
    pub(crate) struct RawIterHashMut<'a, T> {
        tag: Tag,
        tags: &'a [Tag],
        slots: &'a mut [Option<T>],
        later_tags: &'a [Tag],
        later_slots: &'a mut [Option<T>],
    }
    impl<T> RawIterHashMut<'_, T> {
        /// Kalan elemanlar; yalnız `Debug` için.
        pub(crate) fn iter(&self) -> RawIterHashRest<'_, T> {
            RawIterHashRest {
                tag: self.tag,
                tags: self.tags,
                slots: &self.slots[..],
                later_tags: self.later_tags,
                later_slots: &self.later_slots[..],
            }
        }
    }
    impl<T> Default for RawIterHashMut<'_, T> {
        fn default() -> Self {
            RawIterHashMut { tag: Tag::EMPTY, tags: &[], slots: &mut [], later_tags: &[], later_slots: &mut [] }
        }
    }
    impl<'a, T> Iterator for RawIterHashMut<'a, T> {
        type Item = Unique<'a, T>;

        fn next(&mut self) -> Option<Unique<'a, T>> {
            loop {
                let Some((tag, tags)) = self.tags.split_first() else {
                    if self.later_tags.is_empty() {
                        return None;
                    }
                    self.tags = mem::take(&mut self.later_tags);
                    self.slots = mem::take(&mut self.later_slots);
                    continue;
                };
                if *tag == Tag::EMPTY {
                    self.tags = &[];
                    self.later_tags = &[];
                    return None;
                }
                let is_match = *tag == self.tag;
                self.tags = tags;
                let Some((slot, slots)) = mem::take(&mut self.slots).split_first_mut() else {
                    return None;
                };
                self.slots = slots;
                if is_match {
                    if let Some(value) = slot.as_mut() {
                        return Some(Unique(value));
                    }
                }
            }
        }
    }

    pub(crate) struct RawIterHashRest<'a, T> {
        tag: Tag,
        tags: &'a [Tag],
        slots: &'a [Option<T>],
        later_tags: &'a [Tag],
        later_slots: &'a [Option<T>],
    }
    impl<'a, T> Iterator for RawIterHashRest<'a, T> {
        type Item = &'a T;

        fn next(&mut self) -> Option<&'a T> {
            loop {
                let Some((tag, tags)) = self.tags.split_first() else {
                    if self.later_tags.is_empty() {
                        return None;
                    }
                    self.tags = mem::take(&mut self.later_tags);
                    self.slots = self.later_slots;
                    continue;
                };
                if *tag == Tag::EMPTY {
                    self.tags = &[];
                    self.later_tags = &[];
                    return None;
                }
                let is_match = *tag == self.tag;
                self.tags = tags;
                let Some((slot, slots)) = self.slots.split_first() else {
                    return None;
                };
                self.slots = slots;
                if is_match {
                    if let Some(value) = slot.as_ref() {
                        return Some(value);
                    }
                }
            }
        }
    }

    pub(crate) struct RawIntoIter<T, A: Allocator = Global> {
        at: Position,
        slots: Vec<Option<T>>,
        marker: PhantomData<A>,
    }
    impl<T, A: Allocator> RawIntoIter<T, A> {
        pub(crate) fn iter(&self) -> RawIter<'_, T> {
            RawIter { iter: RawIterRange { slots: &self.slots[self.at.index..] }, items: self.at.items }
        }
    }
    impl<T, A: Allocator> Default for RawIntoIter<T, A> {
        fn default() -> Self {
            RawIntoIter { at: Position { index: 0, items: 0 }, slots: Vec::new(), marker: PhantomData }
        }
    }
    impl<T, A: Allocator> Iterator for RawIntoIter<T, A> {
        type Item = T;

        fn next(&mut self) -> Option<T> {
            while self.at.index < self.slots.len() {
                let slot = self.slots[self.at.index].take();
                self.at.index += 1;
                if slot.is_some() {
                    self.at.items -= 1;
                    return slot;
                }
            }
            None
        }

        fn size_hint(&self) -> (usize, Option<usize>) {
            self.at.size_hint()
        }
    }
    impl<T, A: Allocator> ExactSizeIterator for RawIntoIter<T, A> {}
    impl<T, A: Allocator> FusedIterator for RawIntoIter<T, A> {}

    pub(crate) struct RawDrain<'a, T, A: Allocator = Global> {
        inner: RawIntoIter<T, A>,
        marker: PhantomData<&'a RawTable<T, A>>,
    }
    impl<T, A: Allocator> RawDrain<'_, T, A> {
        pub(crate) fn iter(&self) -> RawIter<'_, T> {
            self.inner.iter()
        }
    }
    impl<T, A: Allocator> Iterator for RawDrain<'_, T, A> {
        type Item = T;

        #[inline]
        fn next(&mut self) -> Option<T> {
            self.inner.next()
        }

        fn size_hint(&self) -> (usize, Option<usize>) {
            self.inner.size_hint()
        }
    }
    impl<T, A: Allocator> ExactSizeIterator for RawDrain<'_, T, A> {}
    impl<T, A: Allocator> FusedIterator for RawDrain<'_, T, A> {}

    pub(crate) struct RawExtractIf<'a, T, A: Allocator> {
        pub iter: Position,
        pub table: &'a mut RawTable<T, A>,
    }
    impl<T, A: Allocator> RawExtractIf<'_, T, A> {
        pub(crate) fn next<F>(&mut self, mut f: F) -> Option<T>
        where
            F: FnMut(&mut T) -> bool,
        {
            while self.iter.index < self.table.slots.len() {
                let index = self.iter.index;
                self.iter.index += 1;
                let taken = match self.table.slots[index].as_mut() {
                    Some(value) => {
                        self.iter.items -= 1;
                        f(value)
                    }
                    None => false,
                };
                if taken {
                    return Some(self.table.take(index).0);
                }
            }
            None
        }
    }
}

/// Yalnız testlerin kullandığı kadarı.
#[cfg(all(test, feature = "rattle"))]
#[allow(dead_code)]
mod scopeguard {
    pub(crate) struct ScopeGuard<T, F: FnMut(&mut T)> {
        dropfn: F,
        value: T,
    }

    pub(crate) fn guard<T, F: FnMut(&mut T)>(value: T, dropfn: F) -> ScopeGuard<T, F> {
        ScopeGuard { dropfn, value }
    }

    impl<T, F: FnMut(&mut T)> core::ops::Deref for ScopeGuard<T, F> {
        type Target = T;
        fn deref(&self) -> &T {
            &self.value
        }
    }
    impl<T, F: FnMut(&mut T)> core::ops::DerefMut for ScopeGuard<T, F> {
        fn deref_mut(&mut self) -> &mut T {
            &mut self.value
        }
    }
    impl<T, F: FnMut(&mut T)> Drop for ScopeGuard<T, F> {
        fn drop(&mut self) {
            (self.dropfn)(&mut self.value);
        }
    }
}
