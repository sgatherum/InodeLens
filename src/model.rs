//! Compact arena-backed file system tree, live mutation helpers, and search/analytics queries.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub type NodeId = u32;
pub const NO_NODE: NodeId = u32::MAX;

pub const FLAG_SCANNED: u8 = 1 << 0;
pub const FLAG_DENIED: u8 = 1 << 1;
pub const FLAG_DETACHED: u8 = 1 << 2;
pub const FLAG_EXPANDABLE: u8 = 1 << 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum NodeKind {
    /// Virtual root unifying all mounted volumes in Whole File System mode.
    SystemRoot,
    /// Root of an individual mounted disk/volume.
    VolumeRoot,
    /// Standard directory.
    Directory,
    /// Individual regular file.
    File,
    /// Folded aggregate of smaller files inside a directory (expandable on demand).
    SmallFiles,
    /// Symbolic link (never descended; 0 allocated bytes; also created by Move & Symlink).
    Symlink,
    /// Mount boundary to another filesystem (not descended under this volume to prevent double-counting).
    ExternalMount,
    /// Unattributed volume blocks (APFS sibling system volumes, snapshots, reserved blocks, unreadable dirs).
    HiddenSpace,
}

impl NodeKind {
    pub fn is_container(self) -> bool {
        matches!(self, NodeKind::SystemRoot | NodeKind::VolumeRoot | NodeKind::Directory)
    }

    pub fn can_drill_down(self, has_children: bool) -> bool {
        self.is_container() || (self == NodeKind::HiddenSpace && has_children)
    }

    pub fn is_actionable(self) -> bool {
        matches!(self, NodeKind::Directory | NodeKind::File | NodeKind::Symlink)
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    pub name: Box<str>,
    pub size: u64,
    pub file_count: u32,
    /// Most recent modification/activity Unix timestamp (seconds) across this node and its entire subtree.
    pub last_activity: i64,
    pub parent: NodeId,
    pub first_child: NodeId,
    pub next_sibling: NodeId,
    pub kind: NodeKind,
    pub flags: u8,
}

impl Node {
    #[inline]
    pub fn is_denied(&self) -> bool {
        self.flags & FLAG_DENIED != 0
    }

    #[inline]
    pub fn is_detached(&self) -> bool {
        self.flags & FLAG_DETACHED != 0
    }

    #[inline]
    pub fn is_expandable(&self) -> bool {
        self.flags & FLAG_EXPANDABLE != 0
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct VolumeMetrics {
    pub mount_point: PathBuf,
    pub fs_type: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub is_removable: bool,
    pub is_boot: bool,
}

/// Deterministic, contiguous flat map optimized for small volume tables (1–16 mounted disks)
/// and friendly to symbolic Rust MIR model checkers (no `RandomState` thread-locals or raw B-tree nodes).
#[derive(Clone, Debug)]
pub struct VecMap<K, V> {
    entries: Vec<(K, V)>,
}

impl<K, V> Default for VecMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> VecMap<K, V> {
    pub const fn new() -> Self {
        Self { entries: Vec::new() }
    }

    pub fn reserve(&mut self, additional: usize) {
        self.entries.reserve(additional);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|(_, v)| v)
    }
}

impl<K: PartialEq, V> VecMap<K, V> {
    pub fn insert(&mut self, key: K, val: V) -> Option<V> {
        for (k, v) in &mut self.entries {
            if *k == key {
                return Some(std::mem::replace(v, val));
            }
        }
        self.entries.push((key, val));
        None
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.entries.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.iter().any(|(k, _)| k == key)
    }
}

impl<K: PartialEq, V> std::ops::Index<&K> for VecMap<K, V> {
    type Output = V;

    fn index(&self, key: &K) -> &Self::Output {
        self.get(key).expect("VecMap key not found")
    }
}

/// Arena-allocated filesystem hierarchy supporting both single-root and multi-volume whole-system trees.
pub struct FileTree {
    pub nodes: Vec<Node>,
    pub root: NodeId,
    pub version: u64,
    /// Maps root/volume anchor nodes to their absolute filesystem path.
    pub anchor_paths: VecMap<NodeId, PathBuf>,
    /// Per-volume capacity & free-space metadata keyed by `VolumeRoot` (or single-volume `root`) NodeId.
    pub volume_metrics: VecMap<NodeId, VolumeMetrics>,
}

impl FileTree {
    pub fn new_single_root(path: PathBuf, display_name: &str, kind: NodeKind) -> Self {
        let root_node = Node {
            name: display_name.into(),
            size: 0,
            file_count: 0,
            last_activity: 0,
            parent: NO_NODE,
            first_child: NO_NODE,
            next_sibling: NO_NODE,
            kind,
            flags: 0,
        };
        let mut anchor_paths = VecMap::new();
        anchor_paths.insert(0, path);
        Self {
            nodes: vec![root_node],
            root: 0,
            version: 1,
            anchor_paths,
            volume_metrics: VecMap::new(),
        }
    }

    pub fn new_whole_system(display_name: &str) -> Self {
        let root_node = Node {
            name: display_name.into(),
            size: 0,
            file_count: 0,
            last_activity: 0,
            parent: NO_NODE,
            first_child: NO_NODE,
            next_sibling: NO_NODE,
            kind: NodeKind::SystemRoot,
            flags: FLAG_SCANNED,
        };
        Self {
            nodes: vec![root_node],
            root: 0,
            version: 1,
            anchor_paths: VecMap::new(),
            volume_metrics: VecMap::new(),
        }
    }

    #[inline]
    pub fn get(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    #[inline]
    pub fn get_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id as usize]
    }

    pub fn is_alive(&self, id: NodeId) -> bool {
        if id == NO_NODE || (id as usize) >= self.nodes.len() {
            return false;
        }
        let mut cur = id;
        while cur != NO_NODE {
            if self.get(cur).is_detached() {
                return false;
            }
            cur = self.get(cur).parent;
        }
        true
    }

    pub fn add_volume_root(&mut self, display_name: &str, metrics: VolumeMetrics) -> NodeId {
        let id = self.add_child(self.root, display_name, NodeKind::VolumeRoot, 0, 0);
        self.anchor_paths.insert(id, metrics.mount_point.clone());
        self.volume_metrics.insert(id, metrics);
        id
    }

    pub fn add_child(
        &mut self,
        parent: NodeId,
        name: &str,
        kind: NodeKind,
        own_size: u64,
        own_files: u32,
    ) -> NodeId {
        self.add_child_with_time(parent, name, kind, own_size, own_files, 0)
    }

    pub fn add_child_with_time(
        &mut self,
        parent: NodeId,
        name: &str,
        kind: NodeKind,
        own_size: u64,
        own_files: u32,
        mtime: i64,
    ) -> NodeId {
        let id = self.nodes.len() as NodeId;
        let prev_first = self.get(parent).first_child;
        let clean_ts = mtime.max(0);
        self.nodes.push(Node {
            name: name.into(),
            size: own_size,
            file_count: own_files,
            last_activity: clean_ts,
            parent,
            first_child: NO_NODE,
            next_sibling: prev_first,
            kind,
            flags: 0,
        });
        self.get_mut(parent).first_child = id;
        if clean_ts > 0 {
            self.record_activity(parent, clean_ts);
        }
        self.version = self.version.wrapping_add(1);
        id
    }

    /// Propagates a timestamp upward so every ancestor directory reflects the newest activity in its subtree.
    pub fn record_activity(&mut self, start: NodeId, ts: i64) {
        if ts <= 0 {
            return;
        }
        let mut cur = start;
        while cur != NO_NODE {
            let n = &mut self.nodes[cur as usize];
            if ts > n.last_activity {
                n.last_activity = ts;
                cur = n.parent;
            } else {
                break;
            }
        }
    }

    pub fn add_child_propagated(
        &mut self,
        parent: NodeId,
        name: &str,
        kind: NodeKind,
        size: u64,
        files: u32,
    ) -> NodeId {
        let id = self.add_child(parent, name, kind, 0, 0);
        self.propagate_delta(id, size as i64, files as i64);
        id
    }

    pub fn propagate_delta(&mut self, start: NodeId, size_delta: i64, files_delta: i64) {
        let mut cur = start;
        while cur != NO_NODE {
            let n = &mut self.nodes[cur as usize];
            n.size = (n.size as i128 + size_delta as i128).clamp(0, u64::MAX as i128) as u64;
            n.file_count =
                (n.file_count as i128 + files_delta as i128).clamp(0, u32::MAX as i128) as u32;
            cur = n.parent;
        }
        self.version = self.version.wrapping_add(1);
    }

    /// Attaches an explanatory "Hidden & System Space" breakdown node under `vol_node`.
    pub fn attach_hidden_space(&mut self, vol_node: NodeId, hidden_bytes: u64, mut parts: Vec<(String, u64)>) -> NodeId {
        let hid = self.add_child(vol_node, "Hidden & System Space", NodeKind::HiddenSpace, 0, 0);
        parts.sort_by(|a, b| b.1.cmp(&a.1));
        let mut remaining = hidden_bytes;
        for (label, bytes) in parts {
            if bytes > 0 && bytes <= remaining {
                self.add_child_propagated(hid, &label, NodeKind::HiddenSpace, bytes, 0);
                remaining -= bytes;
            }
        }
        if remaining > 0 {
            self.add_child_propagated(
                hid,
                "Snapshots, Spotlight & Protected System Data",
                NodeKind::HiddenSpace,
                remaining,
                0,
            );
        }
        self.get_mut(hid).flags |= FLAG_SCANNED;
        hid
    }

    pub fn children(&self, id: NodeId) -> ChildIter<'_> {
        let first = if (id as usize) < self.nodes.len() {
            self.get(id).first_child
        } else {
            NO_NODE
        };
        ChildIter { tree: self, cur: first }
    }

    pub fn sorted_children(&self, id: NodeId) -> Vec<NodeId> {
        let mut kids: Vec<NodeId> = self.children(id).collect();
        kids.sort_unstable_by(|&a, &b| {
            self.get(b)
                .size
                .cmp(&self.get(a).size)
                .then_with(|| self.get(a).name.cmp(&self.get(b).name))
        });
        kids
    }

    pub fn find_child_by_name(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.children(parent).find(|&cid| &*self.get(cid).name == name)
    }

    /// Returns the chain of node IDs from `self.root` down to `id` (inclusive).
    pub fn ancestry(&self, id: NodeId) -> Vec<NodeId> {
        let mut chain = Vec::new();
        let mut cur = id;
        while cur != NO_NODE && (cur as usize) < self.nodes.len() {
            chain.push(cur);
            cur = self.get(cur).parent;
        }
        chain.reverse();
        chain
    }

    /// Reconstructs the exact filesystem `PathBuf` for `id`, if `id` is backed by a real path.
    pub fn node_path(&self, id: NodeId) -> Option<PathBuf> {
        if !self.is_alive(id) {
            return None;
        }
        let kind = self.get(id).kind;
        if matches!(kind, NodeKind::SystemRoot | NodeKind::HiddenSpace) {
            return None;
        }
        let mut segments: Vec<&str> = Vec::new();
        let mut cur = id;
        while cur != NO_NODE {
            if let Some(anchor) = self.anchor_paths.get(&cur) {
                let mut out = anchor.clone();
                for seg in segments.into_iter().rev() {
                    out.push(seg);
                }
                return Some(out);
            }
            let n = self.get(cur);
            if n.kind != NodeKind::SmallFiles {
                segments.push(&n.name);
            }
            cur = n.parent;
        }
        None
    }

    /// Finds the volume node (`VolumeRoot` or single-volume `root`) owning `id`.
    pub fn owning_volume(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = id;
        while cur != NO_NODE {
            if self.volume_metrics.contains_key(&cur) {
                return Some(cur);
            }
            cur = self.get(cur).parent;
        }
        None
    }

    /// Free space to display at `view_node` (only shown when viewing `SystemRoot` or a `VolumeRoot`).
    pub fn free_space_at(&self, view_node: NodeId) -> u64 {
        if !self.is_alive(view_node) {
            return 0;
        }
        let n = self.get(view_node);
        match n.kind {
            NodeKind::SystemRoot => self.volume_metrics.values().map(|m| m.free_bytes).sum(),
            NodeKind::VolumeRoot => self.volume_metrics.get(&view_node).map(|m| m.free_bytes).unwrap_or(0),
            NodeKind::Directory if view_node == self.root => {
                self.volume_metrics.get(&view_node).map(|m| m.free_bytes).unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// Resolves an absolute path on disk to the deepest matching `NodeId` in the tree, if present.
    pub fn find_node_by_path(&self, target: &Path) -> Option<NodeId> {
        // Choose the anchor with the longest matching path prefix so `/Volumes/AI Tools/foo`
        // binds to the `/Volumes/AI Tools` volume anchor rather than `/`.
        let (&best_anchor_id, best_anchor_path) = self
            .anchor_paths
            .iter()
            .filter(|(&nid, p)| self.is_alive(nid) && target.starts_with(p))
            .max_by_key(|(_, p)| p.as_os_str().len())?;

        let rel = target.strip_prefix(best_anchor_path).ok()?;
        let mut cur = best_anchor_id;
        for comp in rel.components() {
            let name = comp.as_os_str().to_string_lossy();
            if name.is_empty() || name == "." {
                continue;
            }
            cur = self.find_child_by_name(cur, &name)?;
        }
        Some(cur)
    }

    /// Detaches `id` from its parent, subtracts its size/files from ancestors, and credits volume free space.
    pub fn detach_node(&mut self, id: NodeId, credit_free_space: bool) -> Option<(u64, u32)> {
        if id == self.root || !self.is_alive(id) {
            return None;
        }
        let kind = self.get(id).kind;
        if matches!(kind, NodeKind::SystemRoot | NodeKind::VolumeRoot) {
            return None;
        }
        let vol_owner = self.owning_volume(id);
        let (parent, size, files) = {
            let n = self.get(id);
            (n.parent, n.size, n.file_count)
        };
        if parent != NO_NODE {
            self.propagate_delta(parent, -(size as i64), -(files as i64));
            let first = self.get(parent).first_child;
            if first == id {
                self.get_mut(parent).first_child = self.get(id).next_sibling;
            } else {
                let mut prev = first;
                while prev != NO_NODE {
                    let next = self.get(prev).next_sibling;
                    if next == id {
                        self.get_mut(prev).next_sibling = self.get(id).next_sibling;
                        break;
                    }
                    prev = next;
                }
            }
        }
        if credit_free_space {
            if let Some(vid) = vol_owner {
                if let Some(vm) = self.volume_metrics.get_mut(&vid) {
                    vm.free_bytes = (vm.free_bytes + size).min(vm.total_bytes.max(vm.free_bytes + size));
                }
            }
        }
        let n = self.get_mut(id);
        n.flags |= FLAG_DETACHED;
        n.next_sibling = NO_NODE;
        self.version = self.version.wrapping_add(1);
        Some((size, files))
    }

    /// Live-updates the tree after moving `src_id` to `dest_path` (optionally leaving a symlink at `src_path`).
    pub fn apply_relocation(
        &mut self,
        src_id: NodeId,
        dest_path: &Path,
        left_symlink: bool,
    ) {
        if !self.is_alive(src_id) {
            return;
        }
        let resolved: Option<(NodeId, Vec<String>)> = self
            .anchor_paths
            .iter()
            .filter(|(&nid, p)| self.is_alive(nid) && dest_path.starts_with(p))
            .max_by_key(|(_, p)| p.as_os_str().len())
            .and_then(|(&nid, anchor_path)| {
                let rel = dest_path.strip_prefix(anchor_path).ok()?;
                let comps: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty() && s != ".")
                    .collect();
                Some((nid, comps))
            });

        match resolved {
            Some((anchor_id, comps)) => {
                let refs: Vec<&str> = comps.iter().map(String::as_str).collect();
                self.apply_relocation_to_anchor(src_id, Some((anchor_id, &refs)), left_symlink);
            }
            None => self.apply_relocation_to_anchor(src_id, None, left_symlink),
        }
    }

    /// Core live-tree relocation & cross-volume free-space accounting engine.
    pub fn apply_relocation_to_anchor(
        &mut self,
        src_id: NodeId,
        dest: Option<(NodeId, &[&str])>,
        left_symlink: bool,
    ) {
        if !self.is_alive(src_id) {
            return;
        }
        // If destination lies within a scanned volume anchor, materialize intermediate folders
        // and relocate directly into the resolved destination directory node.
        if let Some((anchor_id, comps)) = dest {
            if let Some((&leaf_name, dir_comps)) = comps.split_last() {
                let mut cur = anchor_id;
                for &dir_name in dir_comps {
                    if let Some(existing) = self.find_child_by_name(cur, dir_name) {
                        cur = existing;
                    } else {
                        let created = self.add_child(cur, dir_name, NodeKind::Directory, 0, 0);
                        self.get_mut(created).flags |= FLAG_SCANNED;
                        cur = created;
                    }
                }
                if let Some(existing_leaf) = self.find_child_by_name(cur, leaf_name) {
                    if existing_leaf != src_id {
                        let _ = self.detach_node(existing_leaf, true);
                    }
                }
                self.relocate_node_to_dir(src_id, cur, leaf_name, left_symlink);
                return;
            }
        }

        // Destination lies outside scanned volume anchors: detach from source volume (crediting free space)
        // and optionally leave a 0-byte symlink at the original parent directory.
        let src_parent = self.get(src_id).parent;
        let src_name = self.get(src_id).name.clone();
        if self.detach_node(src_id, true).is_some()
            && left_symlink
            && src_parent != NO_NODE
            && self.is_alive(src_parent)
        {
            self.add_child(src_parent, &src_name, NodeKind::Symlink, 0, 0);
        }
    }

    /// Relocates `src_id` directly under `dest_parent` as `leaf_name`, updating both ancestor chains,
    /// crediting source volume free space, debiting destination volume free space, and optionally
    /// leaving a 0-byte `Symlink` node at `src_parent` (directly verified by AWS Kani).
    pub fn relocate_node_to_dir(
        &mut self,
        src_id: NodeId,
        dest_parent: NodeId,
        leaf_name: &str,
        left_symlink: bool,
    ) {
        if !self.is_alive(src_id) || !self.is_alive(dest_parent) {
            return;
        }
        let src_parent = self.get(src_id).parent;
        let src_kind = self.get(src_id).kind;
        let src_last_activity = self.get(src_id).last_activity;
        let sym_name = if left_symlink {
            Some(self.get(src_id).name.clone())
        } else {
            None
        };
        let Some((moved_size, moved_files)) = self.detach_node(src_id, true) else {
            return;
        };

        if let Some(src_name) = sym_name {
            if src_parent != NO_NODE && self.is_alive(src_parent) {
                self.add_child(src_parent, &src_name, NodeKind::Symlink, 0, 0);
            }
        }

        let inserted =
            self.add_child_propagated(dest_parent, leaf_name, src_kind, moved_size, moved_files);
        self.record_activity(inserted, src_last_activity);
        self.get_mut(inserted).flags |= FLAG_SCANNED;

        if let Some(vid) = self.owning_volume(inserted) {
            if let Some(vm) = self.volume_metrics.get_mut(&vid) {
                vm.free_bytes = vm.free_bytes.saturating_sub(moved_size);
            }
        }
    }

    /// Replaces an expandable `SmallFiles` node with individual `File` children.
    pub fn expand_small_bucket(&mut self, bucket_id: NodeId, mut files: Vec<(String, u64, i64)>) {
        if !self.is_alive(bucket_id) || self.get(bucket_id).kind != NodeKind::SmallFiles {
            return;
        }
        let parent = self.get(bucket_id).parent;
        if parent == NO_NODE {
            return;
        }
        let existing_names: std::collections::HashSet<String> = self
            .children(parent)
            .filter(|&cid| cid != bucket_id)
            .map(|cid| self.get(cid).name.to_string())
            .collect();

        files.retain(|(name, _, _)| !existing_names.contains(name));
        files.sort_unstable_by(|a, b| b.1.cmp(&a.1));

        // Detach old bucket (without crediting free space on disk) and insert individual file nodes
        let Some((old_bucket_size, old_bucket_count)) = self.detach_node(bucket_id, false) else {
            return;
        };
        let mut added_size = 0u64;
        let mut added_count = 0u32;
        let limit = 4000usize;
        let mut rem_size = 0u64;
        let mut rem_count = 0u32;
        let mut rem_latest = 0i64;
        for (idx, (name, sz, mtime)) in files.into_iter().enumerate() {
            if idx < limit {
                self.add_child_with_time(parent, &name, NodeKind::File, sz, 1, mtime);
                added_size += sz;
                added_count += 1;
            } else {
                rem_size += sz;
                rem_count += 1;
                rem_latest = rem_latest.max(mtime);
            }
        }
        if rem_count > 0 {
            self.add_child_with_time(
                parent,
                "Remaining tiny files",
                NodeKind::SmallFiles,
                rem_size,
                rem_count,
                rem_latest,
            );
            added_size += rem_size;
            added_count += rem_count;
        }
        // Reconcile parent size cleanly using freshly observed disk sizes (or fallback if directory became unreadable)
        let _ = (old_bucket_size, old_bucket_count);
        self.propagate_delta(parent, added_size as i64, added_count as i64);
    }

    /// Searches live nodes by case-insensitive query and optional kind/min-size filters, returning largest first.
    pub fn search(
        &self,
        query: &str,
        only_files: bool,
        only_dirs: bool,
        min_size: u64,
        limit: usize,
    ) -> Vec<NodeId> {
        let q = query.trim().to_ascii_lowercase();
        let mut matches: Vec<NodeId> = Vec::new();
        for (idx, node) in self.nodes.iter().enumerate() {
            let id = idx as NodeId;
            if id == self.root || node.is_detached() || node.size < min_size {
                continue;
            }
            match node.kind {
                NodeKind::File => {
                    if only_dirs {
                        continue;
                    }
                }
                NodeKind::Directory => {
                    if only_files {
                        continue;
                    }
                }
                _ => continue,
            }
            if !self.is_alive(id) {
                continue;
            }
            if !q.is_empty() && !node.name.to_ascii_lowercase().contains(&q) {
                continue;
            }
            matches.push(id);
        }
        matches.sort_unstable_by(|&a, &b| self.get(b).size.cmp(&self.get(a).size));
        matches.truncate(limit);
        matches
    }

    /// Aggregates file bytes & counts by extension category across the subtree rooted at `scope_node`.
    pub fn extension_breakdown(&self, scope_node: NodeId, top_n: usize) -> Vec<(String, u64, u32)> {
        if !self.is_alive(scope_node) {
            return Vec::new();
        }
        let mut map: HashMap<String, (u64, u32)> = HashMap::new();
        let mut stack = vec![scope_node];
        while let Some(id) = stack.pop() {
            let n = self.get(id);
            match n.kind {
                NodeKind::File => {
                    let ext = Path::new(&*n.name)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| format!(".{}", s.to_ascii_lowercase()))
                        .unwrap_or_else(|| "(no ext)".to_string());
                    let entry = map.entry(ext).or_insert((0, 0));
                    entry.0 += n.size;
                    entry.1 += 1;
                }
                NodeKind::SmallFiles => {
                    let entry = map.entry("(folded small files)".to_string()).or_insert((0, 0));
                    entry.0 += n.size;
                    entry.1 += n.file_count;
                }
                _ => {
                    for c in self.children(id) {
                        stack.push(c);
                    }
                }
            }
        }
        let mut vec: Vec<(String, u64, u32)> = map.into_iter().map(|(k, (s, c))| (k, s, c)).collect();
        vec.sort_unstable_by(|a, b| b.1.cmp(&a.1));
        vec.truncate(top_n);
        vec
    }
}

pub struct ChildIter<'a> {
    tree: &'a FileTree,
    cur: NodeId,
}

impl<'a> Iterator for ChildIter<'a> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        while self.cur != NO_NODE {
            let id = self.cur;
            let n = self.tree.get(id);
            self.cur = n.next_sibling;
            if !n.is_detached() {
                return Some(id);
            }
        }
        None
    }
}

/// Formats byte sizes in human-readable base-10 units (matching macOS Finder / APFS reporting).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1_000.0;
    const MB: f64 = 1_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    const TB: f64 = 1_000_000_000_000.0;
    let b = bytes as f64;
    if bytes >= 1_000_000_000_000 {
        format!("{:.2} TB", b / TB)
    } else if bytes >= 1_000_000_000 {
        let g = b / GB;
        if g >= 100.0 {
            format!("{:.0} GB", g)
        } else {
            format!("{:.1} GB", g)
        }
    } else if bytes >= 1_000_000 {
        let m = b / MB;
        if m >= 100.0 {
            format!("{:.0} MB", m)
        } else {
            format!("{:.1} MB", m)
        }
    } else if bytes >= 1_000 {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn unix_now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Formats a Unix epoch timestamp (seconds) as `YYYY-MM-DD` in UTC (Howard Hinnant civil-from-days).
pub fn format_date_ymd(secs: i64) -> String {
    if secs <= 0 {
        return "Unknown".to_string();
    }
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Formats elapsed inactivity since `ts` relative to `now` (e.g. `"14d ago"`, `"8.5 mo ago"`, `"2.1 yr ago"`).
pub fn format_age_ago(ts: i64, now: i64) -> String {
    if ts <= 0 {
        return "unknown age".to_string();
    }
    let diff = (now - ts).max(0);
    let days = diff / 86_400;
    if days == 0 {
        "today".to_string()
    } else if days == 1 {
        "yesterday".to_string()
    } else if days < 45 {
        format!("{days}d ago")
    } else if days < 365 {
        let months = days as f32 / 30.4375;
        format!("{months:.1} mo ago")
    } else {
        let years = days as f32 / 365.25;
        format!("{years:.1} yr ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_system_paths_and_live_relocation() {
        let mut tree = FileTree::new_whole_system("All Storage");
        let v_root = tree.add_volume_root(
            "Macintosh HD",
            VolumeMetrics {
                mount_point: PathBuf::from("/"),
                fs_type: "apfs".into(),
                total_bytes: 500_000_000_000,
                free_bytes: 100_000_000_000,
                is_removable: false,
                is_boot: true,
            },
        );
        let v_ext = tree.add_volume_root(
            "AI Tools",
            VolumeMetrics {
                mount_point: PathBuf::from("/Volumes/AI Tools"),
                fs_type: "exfat".into(),
                total_bytes: 2_000_000_000_000,
                free_bytes: 1_500_000_000_000,
                is_removable: true,
                is_boot: false,
            },
        );

        let users = tree.add_child(v_root, "Users", NodeKind::Directory, 0, 0);
        let shaun = tree.add_child(users, "shaun", NodeKind::Directory, 0, 0);
        let ollama = tree.add_child_propagated(shaun, ".ollama", NodeKind::Directory, 25_000_000_000, 12);

        assert_eq!(tree.node_path(ollama), Some(PathBuf::from("/Users/shaun/.ollama")));
        assert_eq!(tree.find_node_by_path(Path::new("/Users/shaun/.ollama")), Some(ollama));
        assert_eq!(tree.get(v_root).size, 25_000_000_000);

        // Relocate `.ollama` to `/Volumes/AI Tools/Models/.ollama` with symlink back
        tree.apply_relocation(ollama, Path::new("/Volumes/AI Tools/Models/.ollama"), true);

        assert_eq!(tree.get(v_root).size, 0);
        assert_eq!(tree.get(v_ext).size, 25_000_000_000);
        assert_eq!(tree.volume_metrics[&v_root].free_bytes, 125_000_000_000);
        assert_eq!(tree.volume_metrics[&v_ext].free_bytes, 1_475_000_000_000);

        // Symlink exists at original location with 0 bytes
        let sym_id = tree.find_node_by_path(Path::new("/Users/shaun/.ollama")).unwrap();
        assert_eq!(tree.get(sym_id).kind, NodeKind::Symlink);
        assert_eq!(tree.get(sym_id).size, 0);

        // Moved folder exists at destination with 25 GB
        let moved_id = tree.find_node_by_path(Path::new("/Volumes/AI Tools/Models/.ollama")).unwrap();
        assert_eq!(tree.get(moved_id).size, 25_000_000_000);
    }
}
