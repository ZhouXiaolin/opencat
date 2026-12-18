
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayNodeType {
    Element,
    Text,
}

impl OverlayNodeType {
    pub fn dom_node_type(self) -> u8 {
        match self {
            Self::Element => 1,
            Self::Text => 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OverlayNode {
    pub node_type: OverlayNodeType,
    pub tag: String,
    pub text: String,
    pub class_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredNode {
    pub id: String,
    pub parent: String,
    pub order: usize,
    pub tag: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct TreeOverlay {
    nodes: HashMap<String, OverlayNode>,
    next_id: u32,
    materialized: HashMap<String, String>,
    static_children: HashMap<String, Vec<String>>,
    static_text: HashMap<String, String>,
    static_parent: HashMap<String, String>,
    static_tags: HashMap<String, String>,
    static_class: HashMap<String, String>,
    static_ids: std::collections::HashSet<String>,
    attrs: HashMap<String, HashMap<String, String>>,
    overrides: HashMap<String, Vec<String>>,
    parents: HashMap<String, String>,
    persistent: bool,
    declared_fp: u64,
    declared_seen: bool,
}

impl TreeOverlay {
    pub fn set_persistent(&mut self, persistent: bool) {
        self.persistent = persistent;
    }

    pub fn begin_frame(&mut self, declared: &[DeclaredNode]) {
        let mut hf = ahash::AHasher::default();
        for node in declared {
            node.order.hash(&mut hf);
            node.id.hash(&mut hf);
            node.parent.hash(&mut hf);
            node.tag.hash(&mut hf);
            node.text.hash(&mut hf);
        }
        let fp = hf.finish();
        if !self.declared_seen || fp != self.declared_fp {
            self.static_children.clear();
            self.static_text.clear();
            self.static_parent.clear();
            self.static_tags.clear();
            self.static_ids.clear();

            let mut ordered: Vec<&DeclaredNode> = declared.iter().collect();
            ordered.sort_by_key(|n| n.order);
            for node in ordered {
                self.static_ids.insert(node.id.clone());
                self.static_tags.insert(node.id.clone(), node.tag.clone());
                if !node.parent.is_empty() {
                    self.static_parent
                        .insert(node.id.clone(), node.parent.clone());
                    self.static_children
                        .entry(node.parent.clone())
                        .or_default()
                        .push(node.id.clone());
                }
                if !node.text.is_empty() {
                    self.static_text.insert(node.id.clone(), node.text.clone());
                }
            }
            self.declared_fp = fp;
            self.declared_seen = true;
        }
        if !self.persistent {
            self.overrides.clear();
            self.parents.clear();
        }
        self.static_class.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.overrides.is_empty()
    }

    pub fn knows(&self, id: &str) -> bool {
        self.nodes.contains_key(id) || self.static_ids.contains(id)
    }

    pub fn is_static(&self, id: &str) -> bool {
        self.static_ids.contains(id)
    }

    pub fn is_dynamic(&self, id: &str) -> bool {
        self.nodes.contains_key(id)
    }

    pub fn tag_of(&self, id: &str) -> Option<&str> {
        if let Some(node) = self.nodes.get(id) {
            return Some(node.tag.as_str());
        }
        self.static_tags.get(id).map(String::as_str)
    }

    pub fn node_type_of(&self, id: &str) -> OverlayNodeType {
        self.nodes
            .get(id)
            .map(|n| n.node_type)
            .unwrap_or(OverlayNodeType::Element)
    }

    fn alloc_id(&mut self) -> String {
        let id = format!("oc-el-{}", self.next_id);
        self.next_id += 1;
        id
    }

    fn alloc_text(&mut self, text: &str) -> String {
        let id = self.alloc_id();
        self.nodes.insert(
            id.clone(),
            OverlayNode {
                node_type: OverlayNodeType::Text,
                tag: "#text".to_string(),
                text: text.to_string(),
                class_name: String::new(),
            },
        );
        id
    }

    pub fn create_element(&mut self, tag: &str) -> String {
        let id = self.alloc_id();
        self.nodes.insert(
            id.clone(),
            OverlayNode {
                node_type: OverlayNodeType::Element,
                tag: tag.to_ascii_lowercase(),
                text: String::new(),
                class_name: String::new(),
            },
        );
        id
    }

    pub fn class_name_of(&self, id: &str) -> String {
        if let Some(node) = self.nodes.get(id) {
            return node.class_name.clone();
        }
        self.static_class.get(id).cloned().unwrap_or_default()
    }

    pub fn set_class_name(&mut self, id: &str, class_name: &str) -> bool {
        if let Some(node) = self.nodes.get_mut(id) {
            node.class_name = class_name.to_string();
            return true;
        }
        if self.static_ids.contains(id) {
            self.static_class
                .insert(id.to_string(), class_name.to_string());
            return true;
        }
        false
    }

    pub fn attribute_of(&self, id: &str, name: &str) -> Option<String> {
        self.attrs
            .get(id)
            .and_then(|attrs| attrs.get(name))
            .cloned()
    }

    pub fn set_attribute(&mut self, id: &str, name: &str, value: &str) -> bool {
        if !self.knows(id) {
            return false;
        }
        let attrs = self.attrs.entry(id.to_string()).or_default();
        if value.is_empty() {
            attrs.remove(name);
        } else {
            attrs.insert(name.to_string(), value.to_string());
        }
        true
    }

    pub fn create_text_node(&mut self, text: &str) -> String {
        self.alloc_text(text)
    }

    fn ensure_view(&mut self, id: &str) {
        if self.overrides.contains_key(id) || !self.static_ids.contains(id) {
            return;
        }
        let mut view: Vec<String> = Vec::new();
        if let Some(text) = self.static_text.get(id).cloned() {
            let child = match self.materialized.get(id) {
                Some(existing) => {
                    if let Some(node) = self.nodes.get_mut(existing) {
                        node.text = text;
                    }
                    existing.clone()
                }
                None => {
                    let created = self.alloc_text(&text);
                    self.materialized.insert(id.to_string(), created.clone());
                    created
                }
            };
            self.parents.insert(child.clone(), id.to_string());
            view.push(child);
        }
        if let Some(children) = self.static_children.get(id).cloned() {
            for child in children {
                self.parents.insert(child.clone(), id.to_string());
                view.push(child);
            }
        }
        self.overrides.insert(id.to_string(), view);
    }

    fn view_mut(&mut self, id: &str) -> &mut Vec<String> {
        self.ensure_view(id);
        self.overrides.entry(id.to_string()).or_default()
    }

    pub fn children(&mut self, id: &str) -> Vec<(String, u8)> {
        let view = self.view_mut(id).clone();
        view.into_iter()
            .map(|child| {
                let node_type = self.node_type_of(&child).dom_node_type();
                (child, node_type)
            })
            .collect()
    }

    pub fn text_range_of(&mut self, id: &str) -> Option<(usize, usize, String)> {
        let mut start = 0usize;
        let mut cursor = id.to_string();
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 4096 {
                return None;
            }
            let parent = self.parent_of(&cursor)?;
            let view = self.view_mut(&parent).clone();
            let index = view.iter().position(|child| *child == cursor)?;
            for sibling in &view[..index] {
                start += self.text_of(sibling).len();
            }
            if self.is_static(&parent) {
                let own = self.text_of(&cursor).len();
                return Some((start, start + own, parent));
            }
            cursor = parent;
        }
    }

    pub fn leaf_ranges(&mut self, id: &str) -> Vec<(Vec<String>, usize, usize)> {
        let mut out = Vec::new();
        let view = self.view_mut(id).clone();
        let mut offset = 0usize;
        for child in view {
            let len = self.text_of(&child).len();
            self.collect_leaves(&child, &mut Vec::new(), offset, &mut out);
            offset += len;
        }
        out
    }

    fn collect_leaves(
        &mut self,
        id: &str,
        chain: &mut Vec<String>,
        start: usize,
        out: &mut Vec<(Vec<String>, usize, usize)>,
    ) {
        let dynamic = self.is_dynamic(id);
        if dynamic {
            chain.push(id.to_string());
        }
        let view = self.view_mut(id).clone();
        if view.is_empty() {
            let len = self.text_of(id).len();
            if len > 0 {
                out.push((chain.clone(), start, start + len));
            }
        } else {
            let mut offset = start;
            for child in view {
                let len = self.text_of(&child).len();
                self.collect_leaves(&child, chain, offset, out);
                offset += len;
            }
        }
        if dynamic {
            chain.pop();
        }
    }

    pub fn parent_of(&self, id: &str) -> Option<String> {
        self.parents
            .get(id)
            .cloned()
            .or_else(|| self.static_parent.get(id).cloned())
    }

    pub fn siblings(&mut self, id: &str) -> (Option<String>, Option<String>) {
        let Some(parent) = self.parent_of(id) else {
            return (None, None);
        };
        let view = self.view_mut(&parent).clone();
        let Some(index) = view.iter().position(|child| child == id) else {
            return (None, None);
        };
        let prev = index.checked_sub(1).map(|i| view[i].clone());
        let next = view.get(index + 1).cloned();
        (prev, next)
    }

    pub fn text_of(&mut self, id: &str) -> String {
        if let Some(node) = self.nodes.get(id)
            && node.node_type == OverlayNodeType::Text
        {
            return node.text.clone();
        }
        let mut out = String::new();
        for child in self.view_mut(id).clone() {
            out.push_str(&self.text_of(&child));
        }
        out
    }

    fn unlink(&mut self, id: &str) {
        if let Some(old) = self.parents.remove(id) {
            let view = self.view_mut(&old);
            view.retain(|c| c != id);
        }
    }

    pub fn append_child(&mut self, parent: &str, child: &str) -> bool {
        if parent == child || !self.knows(parent) || !self.knows(child) {
            return false;
        }
        self.unlink(child);
        self.parents.insert(child.to_string(), parent.to_string());
        self.view_mut(parent).push(child.to_string());
        true
    }

    pub fn insert_before(&mut self, parent: &str, child: &str, reference: Option<&str>) -> bool {
        if parent == child || !self.knows(parent) || !self.knows(child) {
            return false;
        }
        let Some(reference) = reference else {
            return self.append_child(parent, child);
        };
        if reference == child {
            return true;
        }
        self.unlink(child);
        self.parents.insert(child.to_string(), parent.to_string());
        let view = self.view_mut(parent);
        match view.iter().position(|c| c == reference) {
            Some(index) => view.insert(index, child.to_string()),
            None => view.push(child.to_string()),
        }
        true
    }

    pub fn remove_child(&mut self, parent: &str, child: &str) -> bool {
        let view = self.view_mut(parent);
        let before = view.len();
        view.retain(|c| c != child);
        if view.len() == before {
            return false;
        }
        self.parents.remove(child);
        true
    }

    pub fn replace_with(&mut self, old_child: &str, new_children: &[String]) -> bool {
        let Some(parent) = self.parent_of(old_child) else {
            return false;
        };
        for child in new_children {
            if child != old_child {
                self.unlink(child);
            }
        }
        let view = self.view_mut(&parent);
        let Some(index) = view.iter().position(|c| c == old_child) else {
            return false;
        };
        view.splice(index..index + 1, new_children.iter().cloned());
        self.parents.remove(old_child);
        for child in new_children {
            self.parents.insert(child.clone(), parent.clone());
        }
        true
    }

    pub fn replace_child(&mut self, parent: &str, new_child: &str, old_child: &str) -> bool {
        if self.parent_of(old_child).as_deref() != Some(parent) {
            return false;
        }
        self.replace_with(old_child, &[new_child.to_string()])
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let Some(parent) = self.parent_of(id) else {
            return false;
        };
        self.remove_child(&parent, id)
    }

    pub fn set_text(&mut self, id: &str, text: &str) -> bool {
        if let Some(node) = self.nodes.get_mut(id)
            && node.node_type == OverlayNodeType::Text
        {
            node.text = text.to_string();
            return true;
        }
        if !self.knows(id) {
            return false;
        }
        for child in std::mem::take(self.view_mut(id)) {
            self.parents.remove(&child);
        }
        if !text.is_empty() {
            let child = self.alloc_text(text);
            self.parents.insert(child.clone(), id.to_string());
            self.view_mut(id).push(child);
        }
        true
    }

    pub fn normalize(&mut self, id: &str) -> bool {
        if !self.knows(id) {
            return false;
        }
        let view = self.view_mut(id).clone();
        let mut merged: Vec<String> = Vec::with_capacity(view.len());
        for child in view {
            let is_text = self.node_type_of(&child) == OverlayNodeType::Text;
            if is_text {
                let text = self.text_of(&child);
                if text.is_empty() {
                    self.parents.remove(&child);
                    continue;
                }
                if let Some(last) = merged.last()
                    && self.node_type_of(last) == OverlayNodeType::Text
                {
                    let last = last.clone();
                    let combined = format!("{}{}", self.text_of(&last), text);
                    self.set_text(&last, &combined);
                    self.parents.remove(&child);
                    continue;
                }
            }
            merged.push(child);
        }
        self.overrides.insert(id.to_string(), merged);
        true
    }

    pub fn clone_node(&mut self, id: &str, deep: bool) -> Option<String> {
        if self.node_type_of(id) == OverlayNodeType::Text {
            let text = self.text_of(id);
            return Some(self.alloc_text(&text));
        }
        let tag = self.tag_of(id)?.to_string();
        let new_id = self.create_element(&tag);
        if deep {
            for (child, _) in self.children(id) {
                if let Some(cloned) = self.clone_node(&child, true) {
                    self.append_child(&new_id, &cloned);
                }
            }
        }
        Some(new_id)
    }
}
