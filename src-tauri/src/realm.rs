//! Pure-Rust read-only parser for Realm Core (`T-DB`) database files,
//! built specifically to inspect osu!lazer's `client.realm` without C++ FFI.

use std::collections::HashMap;
use std::path::Path;

const FOOTER_MAGIC: u64 = 0x3034_1252_37E5_26C8;
const NODE_HEADER_SIZE: usize = 8;
const CLUSTER_NODE_SHIFT: usize = 8; // REALM_MAX_BPNODE_SIZE = 1000 > 256 -> shift = 8
const MAX_TREE_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WidthType {
    Bits = 0,
    Multiply = 1,
    Ignore = 2,
}

#[derive(Debug, Clone, Copy)]
struct NodeHeader {
    data_offset: usize,
    is_inner_bptree: bool,
    has_refs: bool,
    context_flag: bool,
    wtype: WidthType,
    width: usize,
    size: usize,
}

#[derive(Debug, Clone)]
pub enum RealmValue {
    Null,
    Int(i64),
    Bool(bool),
    String(String),
    TimestampMs(i64),
    Uuid(String),
    Link(i64),
    LinkList(Vec<i64>),
    StringList(Vec<String>),
}

impl RealmValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            RealmValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            RealmValue::Int(v) | RealmValue::TimestampMs(v) | RealmValue::Link(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            RealmValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_link(&self) -> Option<i64> {
        match self {
            RealmValue::Link(k) if *k >= 0 => Some(*k),
            _ => None,
        }
    }

    pub fn as_link_list(&self) -> &[i64] {
        match self {
            RealmValue::LinkList(v) => v.as_slice(),
            _ => &[],
        }
    }

    pub fn as_string_list(&self) -> &[String] {
        match self {
            RealmValue::StringList(v) => v.as_slice(),
            _ => &[],
        }
    }

    pub fn to_id_string(&self) -> Option<String> {
        match self {
            RealmValue::Uuid(s) | RealmValue::String(s) => Some(s.clone()),
            RealmValue::Int(v) => Some(v.to_string()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ColumnSpec {
    pub name: String,
    pub col_type: u8,
    pub nullable: bool,
    pub is_list: bool,
    pub leaf_ndx: usize,
    pub enum_keys_ref: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct TableInfo {
    pub name: String,
    pub columns: Vec<ColumnSpec>,
    pub cluster_root_ref: Option<usize>,
}

pub type RealmRow = HashMap<String, RealmValue>;

pub struct RealmReader {
    data: Vec<u8>,
    tables: HashMap<String, TableInfo>,
}

impl RealmReader {
    pub fn open(path: &Path) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| format!("Failed to read client.realm: {e}"))?;
        Self::from_bytes(data)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Self, String> {
        if data.len() < 24 {
            return Err("client.realm is too small".to_string());
        }
        if &data[16..20] != b"T-DB" {
            return Err("Invalid Realm T-DB header mnemonic".to_string());
        }
        let top0 = u64::from_le_bytes(data[0..8].try_into().unwrap());
        let top1 = u64::from_le_bytes(data[8..16].try_into().unwrap());
        let flags = data[23];
        let slot = (flags & 1) as usize;
        let mut top_ref = if slot == 1 { top1 } else { top0 };

        if slot == 0 && top_ref == u64::MAX {
            if data.len() < 40 {
                return Err("Truncated streaming Realm file".to_string());
            }
            let footer_start = data.len() - 16;
            let f_ref = u64::from_le_bytes(data[footer_start..footer_start + 8].try_into().unwrap());
            let cookie =
                u64::from_le_bytes(data[footer_start + 8..footer_start + 16].try_into().unwrap());
            if cookie != FOOTER_MAGIC {
                return Err("Invalid Realm streaming footer magic".to_string());
            }
            top_ref = f_ref;
        }

        if top_ref == 0 || (top_ref % 8) != 0 || (top_ref as usize) >= data.len() {
            return Err("Invalid Realm top_ref offset".to_string());
        }

        let mut reader = Self {
            data,
            tables: HashMap::new(),
        };
        reader.load_group(top_ref as usize)?;
        Ok(reader)
    }

    pub fn has_table(&self, class_name: &str) -> bool {
        self.tables.contains_key(class_name)
    }

    fn parse_node(&self, offset: usize) -> Result<NodeHeader, String> {
        if offset == 0 || offset + NODE_HEADER_SIZE > self.data.len() {
            return Err(format!("Node ref {offset} out of bounds"));
        }
        let h = &self.data[offset..offset + NODE_HEADER_SIZE];
        let flags = h[4];
        let wtype = match (flags & 0x18) >> 3 {
            0 => WidthType::Bits,
            1 => WidthType::Multiply,
            2 => WidthType::Ignore,
            _ => return Err("Unknown Realm node width type".to_string()),
        };
        let width_code = (flags & 0x07) as usize;
        let width = (1usize << width_code) >> 1;
        let size = ((h[5] as usize) << 16) | ((h[6] as usize) << 8) | (h[7] as usize);

        let payload_bytes = match wtype {
            WidthType::Bits => (size.saturating_mul(width) + 7) >> 3,
            WidthType::Multiply => size.saturating_mul(width),
            WidthType::Ignore => size,
        };
        let data_offset = offset + NODE_HEADER_SIZE;
        if data_offset.saturating_add(payload_bytes) > self.data.len() {
            return Err(format!("Node payload at {offset} exceeds file bounds"));
        }

        Ok(NodeHeader {
            data_offset,
            is_inner_bptree: (flags & 0x80) != 0,
            has_refs: (flags & 0x40) != 0,
            context_flag: (flags & 0x20) != 0,
            wtype,
            width,
            size,
        })
    }

    fn array_get_i64(&self, node: &NodeHeader, ndx: usize) -> Result<i64, String> {
        if ndx >= node.size {
            return Err("Array index out of bounds".to_string());
        }
        let d = &self.data[node.data_offset..];
        let val = match node.width {
            0 => 0,
            1 => ((d[ndx >> 3] >> (ndx & 7)) & 1) as i64,
            2 => ((d[ndx >> 2] >> ((ndx & 3) << 1)) & 3) as i64,
            4 => ((d[ndx >> 1] >> ((ndx & 1) << 2)) & 0x0F) as i64,
            8 => (d[ndx] as i8) as i64,
            16 => i16::from_le_bytes(d[ndx * 2..ndx * 2 + 2].try_into().unwrap()) as i64,
            32 => i32::from_le_bytes(d[ndx * 4..ndx * 4 + 4].try_into().unwrap()) as i64,
            64 => i64::from_le_bytes(d[ndx * 8..ndx * 8 + 8].try_into().unwrap()),
            _ => return Err(format!("Unsupported bit width {}", node.width)),
        };
        Ok(val)
    }

    fn array_get_u64(&self, node: &NodeHeader, ndx: usize) -> Result<u64, String> {
        if ndx >= node.size {
            return Err("Unsigned array index out of bounds".to_string());
        }
        let d = &self.data[node.data_offset..];
        let bit_width = match node.wtype {
            WidthType::Multiply => node.width * 8,
            WidthType::Bits => node.width,
            WidthType::Ignore => 8,
        };
        let val = match bit_width {
            0 => 0,
            1 => ((d[ndx >> 3] >> (ndx & 7)) & 1) as u64,
            2 => ((d[ndx >> 2] >> ((ndx & 3) << 1)) & 3) as u64,
            4 => ((d[ndx >> 1] >> ((ndx & 1) << 2)) & 0x0F) as u64,
            8 => d[ndx] as u64,
            16 => u16::from_le_bytes(d[ndx * 2..ndx * 2 + 2].try_into().unwrap()) as u64,
            32 => u32::from_le_bytes(d[ndx * 4..ndx * 4 + 4].try_into().unwrap()) as u64,
            64 => u64::from_le_bytes(d[ndx * 8..ndx * 8 + 8].try_into().unwrap()),
            _ => return Err(format!("Unsupported unsigned bit width {bit_width}")),
        };
        Ok(val)
    }

    fn array_get_ref(&self, node: &NodeHeader, ndx: usize) -> Result<Option<usize>, String> {
        if ndx >= node.size {
            return Ok(None);
        }
        let raw = self.array_get_i64(node, ndx)? as u64;
        if raw == 0 || (raw & 1) != 0 {
            Ok(None)
        } else {
            Ok(Some(raw as usize))
        }
    }

    fn read_short_string(
        &self,
        node: &NodeHeader,
        ndx: usize,
        nullable: bool,
    ) -> Result<Option<String>, String> {
        if ndx >= node.size {
            return Ok(None);
        }
        if node.width == 0 {
            return Ok(if nullable { None } else { Some(String::new()) });
        }
        let start = node.data_offset + ndx * node.width;
        let block = &self.data[start..start + node.width];
        let pad = block[node.width - 1] as usize;
        if pad >= node.width {
            return Ok(if nullable { None } else { Some(String::new()) });
        }
        let len = (node.width - 1) - pad;
        Ok(Some(String::from_utf8_lossy(&block[..len]).into_owned()))
    }

    fn read_small_blobs_string_preparsed(
        &self,
        offsets: &NodeHeader,
        blob: &NodeHeader,
        nulls: Option<&NodeHeader>,
        ndx: usize,
    ) -> Result<Option<String>, String> {
        if ndx >= offsets.size {
            return Ok(None);
        }
        if let Some(nulls_node) = nulls {
            if ndx < nulls_node.size && self.array_get_i64(nulls_node, ndx)? != 0 {
                return Ok(None);
            }
        }
        let begin = if ndx == 0 {
            0usize
        } else {
            self.array_get_i64(offsets, ndx - 1)?.max(0) as usize
        };
        let end = self.array_get_i64(offsets, ndx)?.max(0) as usize;
        if end < begin || end > blob.size {
            return Ok(None);
        }
        let slice = &self.data[blob.data_offset + begin..blob.data_offset + end];
        let trimmed = slice.strip_suffix(&[0]).unwrap_or(slice);
        Ok(Some(String::from_utf8_lossy(trimmed).into_owned()))
    }

    fn read_small_blobs_string(
        &self,
        node: &NodeHeader,
        ndx: usize,
    ) -> Result<Option<String>, String> {
        let Some(offsets_ref) = self.array_get_ref(node, 0)? else {
            return Ok(None);
        };
        let Some(blob_ref) = self.array_get_ref(node, 1)? else {
            return Ok(None);
        };
        let offsets = self.parse_node(offsets_ref)?;
        let blob = self.parse_node(blob_ref)?;
        let nulls = if node.size >= 3 {
            self.array_get_ref(node, 2)?
                .map(|r| self.parse_node(r))
                .transpose()?
        } else {
            None
        };
        self.read_small_blobs_string_preparsed(&offsets, &blob, nulls.as_ref(), ndx)
    }

    fn read_big_blobs_string(
        &self,
        node: &NodeHeader,
        ndx: usize,
    ) -> Result<Option<String>, String> {
        let Some(blob_ref) = self.array_get_ref(node, ndx)? else {
            return Ok(None);
        };
        let blob = self.parse_node(blob_ref)?;
        let slice = &self.data[blob.data_offset..blob.data_offset + blob.size];
        let trimmed = slice.strip_suffix(&[0]).unwrap_or(slice);
        Ok(Some(String::from_utf8_lossy(trimmed).into_owned()))
    }

    fn read_string_from_node(
        &self,
        node: &NodeHeader,
        ndx: usize,
        nullable: bool,
        enum_keys_ref: Option<usize>,
    ) -> Result<Option<String>, String> {
        if !node.has_refs {
            if node.wtype == WidthType::Multiply {
                self.read_short_string(node, ndx, nullable)
            } else if let Some(ek_ref) = enum_keys_ref {
                let enum_idx = self.array_get_i64(node, ndx)?.max(0) as usize;
                let ek_node = self.parse_node(ek_ref)?;
                self.read_string_from_node(&ek_node, enum_idx, nullable, None)
            } else {
                Ok(None)
            }
        } else if !node.context_flag {
            self.read_small_blobs_string(node, ndx)
        } else {
            self.read_big_blobs_string(node, ndx)
        }
    }

    fn read_string_from_leaf(
        &self,
        leaf_ref: usize,
        ndx: usize,
        nullable: bool,
        enum_keys_ref: Option<usize>,
    ) -> Result<Option<String>, String> {
        let node = self.parse_node(leaf_ref)?;
        self.read_string_from_node(&node, ndx, nullable, enum_keys_ref)
    }

    fn string_leaf_len(&self, leaf_ref: usize) -> Result<usize, String> {
        let node = self.parse_node(leaf_ref)?;
        if !node.has_refs || node.context_flag {
            Ok(node.size)
        } else if let Some(offsets_ref) = self.array_get_ref(&node, 0)? {
            Ok(self.parse_node(offsets_ref)?.size)
        } else {
            Ok(0)
        }
    }

    fn load_group(&mut self, top_ref: usize) -> Result<(), String> {
        let group = self.parse_node(top_ref)?;
        if group.size < 2 {
            return Err("Realm group array missing table slots".to_string());
        }
        let Some(names_ref) = self.array_get_ref(&group, 0)? else {
            return Ok(());
        };
        let Some(tables_ref) = self.array_get_ref(&group, 1)? else {
            return Ok(());
        };
        let names_node = self.parse_node(names_ref)?;
        let tables_node = self.parse_node(tables_ref)?;
        let count = names_node.size.min(tables_node.size);

        for i in 0..count {
            let raw_name = self
                .read_short_string(&names_node, i, false)?
                .unwrap_or_default();
            if raw_name.is_empty() {
                continue;
            }
            let class_name = raw_name
                .strip_prefix("class_")
                .unwrap_or(&raw_name)
                .to_string();
            let Some(t_ref) = self.array_get_ref(&tables_node, i)? else {
                continue;
            };
            if let Ok(info) = self.parse_table_info(&class_name, t_ref) {
                self.tables.insert(class_name, info);
            }
        }
        Ok(())
    }

    fn parse_table_info(&self, name: &str, table_ref: usize) -> Result<TableInfo, String> {
        let top = self.parse_node(table_ref)?;
        if top.size < 3 {
            return Err("Table top array too small".to_string());
        }
        let spec_ref = self
            .array_get_ref(&top, 0)?
            .ok_or_else(|| "Missing table Spec ref".to_string())?;
        let cluster_root_ref = self.array_get_ref(&top, 2)?;

        let spec = self.parse_node(spec_ref)?;
        let types_ref = self
            .array_get_ref(&spec, 0)?
            .ok_or_else(|| "Missing Spec types".to_string())?;
        let names_ref = self
            .array_get_ref(&spec, 1)?
            .ok_or_else(|| "Missing Spec names".to_string())?;
        let attrs_ref = self.array_get_ref(&spec, 2)?;
        let enumkeys_ref = if spec.size > 4 {
            self.array_get_ref(&spec, 4)?
        } else {
            None
        };
        let colkeys_ref = if spec.size > 5 {
            self.array_get_ref(&spec, 5)?
        } else {
            None
        };

        let types_node = self.parse_node(types_ref)?;
        let names_len = self.string_leaf_len(names_ref)?;
        let attrs_node = attrs_ref.map(|r| self.parse_node(r)).transpose()?;
        let enumkeys_node = enumkeys_ref.map(|r| self.parse_node(r)).transpose()?;
        let colkeys_node = colkeys_ref.map(|r| self.parse_node(r)).transpose()?;

        let mut columns = Vec::new();
        let mut public_ndx = 0usize;

        for spec_ndx in 0..types_node.size {
            let raw_type = (self.array_get_i64(&types_node, spec_ndx)? & 0xFFFF) as u8;
            // ColumnType::BackLink == 14 has no entry in m_names or m_enumkeys
            if raw_type == 14 {
                continue;
            }
            if public_ndx >= names_len {
                break;
            }
            let col_name = self
                .read_string_from_leaf(names_ref, public_ndx, false, None)?
                .unwrap_or_default();
            let attr_from_spec = if let Some(ref an) = attrs_node {
                if spec_ndx < an.size {
                    self.array_get_i64(an, spec_ndx)? as u32
                } else {
                    0
                }
            } else {
                0
            };

            let (leaf_ndx, col_type, attr_mask) = if let Some(ref ckn) = colkeys_node {
                if spec_ndx < ckn.size {
                    let ck = self.array_get_i64(ckn, spec_ndx)? as u64;
                    let idx = (ck & 0xFFFF) as usize;
                    let ctype = ((ck >> 16) & 0x3F) as u8;
                    let cattr = ((ck >> 22) & 0xFF) as u32;
                    (idx, ctype, cattr | attr_from_spec)
                } else {
                    (public_ndx, raw_type, attr_from_spec)
                }
            } else {
                (public_ndx, raw_type, attr_from_spec)
            };

            let enum_ref = if let Some(ref ekn) = enumkeys_node {
                if public_ndx < ekn.size {
                    self.array_get_ref(ekn, public_ndx)?
                } else {
                    None
                }
            } else {
                None
            };

            columns.push(ColumnSpec {
                name: col_name,
                col_type,
                nullable: (attr_mask & 16) != 0,
                is_list: (attr_mask & 32) != 0,
                leaf_ndx,
                enum_keys_ref: enum_ref,
            });
            public_ndx += 1;
        }

        Ok(TableInfo {
            name: name.to_string(),
            columns,
            cluster_root_ref,
        })
    }

    /// Reads all objects in `class_name`, keyed by their 64-bit `ObjKey`.
    pub fn read_table_by_key(&self, class_name: &str) -> Result<HashMap<i64, RealmRow>, String> {
        let mut map = HashMap::new();
        for (k, row) in self.read_table_entries(class_name)? {
            map.insert(k, row);
        }
        Ok(map)
    }

    /// Reads all objects in `class_name` in storage order as `(ObjKey, RealmRow)`.
    pub fn read_table_entries(&self, class_name: &str) -> Result<Vec<(i64, RealmRow)>, String> {
        let Some(table) = self.tables.get(class_name) else {
            return Ok(Vec::new());
        };
        let Some(root_ref) = table.cluster_root_ref else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        self.traverse_cluster_node(table, root_ref, 0, 0, &mut out)?;
        Ok(out)
    }

    fn traverse_cluster_node(
        &self,
        table: &TableInfo,
        node_ref: usize,
        key_offset: u64,
        depth: usize,
        out: &mut Vec<(i64, RealmRow)>,
    ) -> Result<(), String> {
        if depth > MAX_TREE_DEPTH {
            return Err("Realm cluster B+tree exceeded maximum depth".to_string());
        }
        let node = self.parse_node(node_ref)?;
        if node.is_inner_bptree {
            // ClusterNodeInner: slot 0 = optional key array ref, slot 1 = tagged subtree depth,
            // slot 2 = tagged subtree size, slot 3.. = child node refs
            if node.size < 3 {
                return Ok(());
            }
            let keys_node = self
                .array_get_ref(&node, 0)?
                .map(|r| self.parse_node(r))
                .transpose()?;
            let sub_depth = (self.array_get_i64(&node, 1)? as u64) >> 1;
            let shift = (sub_depth as usize) * CLUSTER_NODE_SHIFT;
            let num_children = node.size - 3;

            for child_ndx in 0..num_children {
                let Some(child_ref) = self.array_get_ref(&node, child_ndx + 3)? else {
                    continue;
                };
                let child_key_offs = if let Some(ref kn) = keys_node {
                    if child_ndx < kn.size {
                        self.array_get_u64(kn, child_ndx)?
                    } else {
                        0
                    }
                } else {
                    (child_ndx as u64) << shift
                };
                self.traverse_cluster_node(
                    table,
                    child_ref,
                    key_offset.wrapping_add(child_key_offs),
                    depth + 1,
                    out,
                )?;
            }
        } else {
            self.read_cluster_leaf(table, &node, key_offset, out)?;
        }
        Ok(())
    }

    fn read_cluster_leaf(
        &self,
        table: &TableInfo,
        cluster: &NodeHeader,
        key_offset: u64,
        out: &mut Vec<(i64, RealmRow)>,
    ) -> Result<(), String> {
        if cluster.size == 0 {
            return Ok(());
        }
        let slot0 = self.array_get_i64(cluster, 0)? as u64;
        let (row_count, keys_node) = if (slot0 & 1) != 0 {
            ((slot0 >> 1) as usize, None)
        } else if slot0 == 0 {
            (0, None)
        } else {
            let kn = self.parse_node(slot0 as usize)?;
            (kn.size, Some(kn))
        };

        if row_count == 0 {
            return Ok(());
        }

        let mut rows: Vec<(i64, RealmRow)> = (0..row_count)
            .map(|r| {
                let rel_key = if let Some(ref kn) = keys_node {
                    self.array_get_u64(kn, r).unwrap_or(r as u64)
                } else {
                    r as u64
                };
                let obj_key = key_offset.wrapping_add(rel_key) as i64;
                (obj_key, HashMap::with_capacity(table.columns.len()))
            })
            .collect();

        for col in &table.columns {
            let slot = col.leaf_ndx + 1;
            if slot >= cluster.size {
                continue;
            }
            let Some(col_ref) = self.array_get_ref(cluster, slot)? else {
                continue;
            };
            let Ok(col_node) = self.parse_node(col_ref) else {
                continue;
            };
            self.populate_column_values(col, &col_node, &mut rows);
        }

        out.extend(rows);
        Ok(())
    }

    fn populate_column_values(
        &self,
        col: &ColumnSpec,
        col_node: &NodeHeader,
        rows: &mut [(i64, RealmRow)],
    ) {
        if col.is_list {
            for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                let val = match self.array_get_ref(col_node, row_ndx) {
                    Ok(Some(list_root)) => match col.col_type {
                        12 => {
                            let mut links = Vec::new();
                            if self.collect_bptree_links(list_root, 0, &mut links).is_ok() {
                                RealmValue::LinkList(links)
                            } else {
                                RealmValue::Null
                            }
                        }
                        2 => {
                            let mut strings = Vec::new();
                            if self
                                .collect_bptree_strings(list_root, col.nullable, 0, &mut strings)
                                .is_ok()
                            {
                                RealmValue::StringList(strings)
                            } else {
                                RealmValue::Null
                            }
                        }
                        _ => RealmValue::Null,
                    },
                    Ok(None) => match col.col_type {
                        12 => RealmValue::LinkList(Vec::new()),
                        2 => RealmValue::StringList(Vec::new()),
                        _ => RealmValue::Null,
                    },
                    Err(_) => RealmValue::Null,
                };
                if !matches!(val, RealmValue::Null) {
                    row_map.insert(col.name.clone(), val);
                }
            }
            return;
        }

        match col.col_type {
            // Int
            0 => {
                if col.nullable {
                    let Ok(null_val) = self.array_get_i64(col_node, 0) else {
                        return;
                    };
                    for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                        if row_ndx + 1 >= col_node.size {
                            break;
                        }
                        if let Ok(v) = self.array_get_i64(col_node, row_ndx + 1) {
                            if v != null_val {
                                row_map.insert(col.name.clone(), RealmValue::Int(v));
                            }
                        }
                    }
                } else {
                    for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                        if let Ok(v) = self.array_get_i64(col_node, row_ndx) {
                            row_map.insert(col.name.clone(), RealmValue::Int(v));
                        }
                    }
                }
            }
            // Bool (ArrayBool / ArrayBoolNull uses 3 for null)
            1 => {
                for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                    if let Ok(v) = self.array_get_i64(col_node, row_ndx) {
                        if v != 3 {
                            row_map.insert(col.name.clone(), RealmValue::Bool(v != 0));
                        }
                    }
                }
            }
            // String (pre-parse SmallBlobs / EnumKeys once per cluster leaf!)
            2 => {
                if !col_node.has_refs {
                    if col_node.wtype == WidthType::Multiply {
                        for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                            if let Ok(Some(s)) =
                                self.read_short_string(col_node, row_ndx, col.nullable)
                            {
                                row_map.insert(col.name.clone(), RealmValue::String(s));
                            }
                        }
                    } else if let Some(ek_ref) = col.enum_keys_ref {
                        let Ok(ek_node) = self.parse_node(ek_ref) else {
                            return;
                        };
                        for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                            if let Ok(idx) = self.array_get_i64(col_node, row_ndx) {
                                if idx >= 0 {
                                    if let Ok(Some(s)) = self.read_string_from_node(
                                        &ek_node,
                                        idx as usize,
                                        col.nullable,
                                        None,
                                    ) {
                                        row_map.insert(col.name.clone(), RealmValue::String(s));
                                    }
                                }
                            }
                        }
                    }
                } else if !col_node.context_flag {
                    let Ok(Some(off_ref)) = self.array_get_ref(col_node, 0) else {
                        return;
                    };
                    let Ok(Some(blob_ref)) = self.array_get_ref(col_node, 1) else {
                        return;
                    };
                    let (Ok(offsets), Ok(blob)) =
                        (self.parse_node(off_ref), self.parse_node(blob_ref))
                    else {
                        return;
                    };
                    let nulls = if col_node.size >= 3 {
                        self.array_get_ref(col_node, 2)
                            .ok()
                            .flatten()
                            .and_then(|r| self.parse_node(r).ok())
                    } else {
                        None
                    };
                    for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                        if let Ok(Some(s)) = self.read_small_blobs_string_preparsed(
                            &offsets,
                            &blob,
                            nulls.as_ref(),
                            row_ndx,
                        ) {
                            row_map.insert(col.name.clone(), RealmValue::String(s));
                        }
                    }
                } else {
                    for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                        if let Ok(Some(s)) = self.read_big_blobs_string(col_node, row_ndx) {
                            row_map.insert(col.name.clone(), RealmValue::String(s));
                        }
                    }
                }
            }
            // Timestamp (pre-parse sec_node & ns_node once per cluster leaf!)
            8 => {
                let Ok(Some(sec_ref)) = self.array_get_ref(col_node, 0) else {
                    return;
                };
                let Ok(sec_node) = self.parse_node(sec_ref) else {
                    return;
                };
                let Ok(null_val) = self.array_get_i64(&sec_node, 0) else {
                    return;
                };
                let ns_node = self
                    .array_get_ref(col_node, 1)
                    .ok()
                    .flatten()
                    .and_then(|r| self.parse_node(r).ok());
                for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                    if row_ndx + 1 >= sec_node.size {
                        break;
                    }
                    let Ok(secs) = self.array_get_i64(&sec_node, row_ndx + 1) else {
                        continue;
                    };
                    if secs == null_val {
                        continue;
                    }
                    let nanos = ns_node
                        .as_ref()
                        .filter(|nn| row_ndx < nn.size)
                        .and_then(|nn| self.array_get_i64(nn, row_ndx).ok())
                        .unwrap_or(0);
                    let ms = secs
                        .saturating_mul(1000)
                        .saturating_add(nanos / 1_000_000);
                    row_map.insert(col.name.clone(), RealmValue::TimestampMs(ms));
                }
            }
            // Link (ArrayKey in Cluster stores ObjKey + 1, so 0 == null)
            12 => {
                for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                    if let Ok(raw) = self.array_get_i64(col_node, row_ndx) {
                        if raw > 0 {
                            row_map.insert(col.name.clone(), RealmValue::Link(raw - 1));
                        }
                    }
                }
            }
            // UUID
            17 => {
                if col_node.width == 0 || col_node.size == 0 {
                    return;
                }
                let block_size = 16 * 8 + 1;
                let d = &self.data[col_node.data_offset..];
                for (row_ndx, (_, row_map)) in rows.iter_mut().enumerate() {
                    let base_byte = (row_ndx / 8) * block_size;
                    let elem_idx = row_ndx % 8;
                    let byte_start = base_byte + 1 + elem_idx * 16;
                    if byte_start + 16 > col_node.size {
                        break;
                    }
                    if (d[base_byte] & (1 << elem_idx)) != 0 {
                        continue;
                    }
                    if let Ok(u) = uuid::Uuid::from_slice(&d[byte_start..byte_start + 16]) {
                        row_map.insert(col.name.clone(), RealmValue::Uuid(u.to_string()));
                    }
                }
            }
            _ => {}
        }
    }

    fn collect_bptree_links(
        &self,
        node_ref: usize,
        depth: usize,
        out: &mut Vec<i64>,
    ) -> Result<(), String> {
        if depth > MAX_TREE_DEPTH {
            return Err("Realm LinkList B+tree exceeded maximum depth".to_string());
        }
        let node = self.parse_node(node_ref)?;
        if node.is_inner_bptree {
            if node.size >= 3 {
                for i in 1..(node.size - 1) {
                    if let Some(child_ref) = self.array_get_ref(&node, i)? {
                        self.collect_bptree_links(child_ref, depth + 1, out)?;
                    }
                }
            }
        } else {
            for i in 0..node.size {
                let k = self.array_get_i64(&node, i)?;
                if k >= 0 {
                    out.push(k);
                }
            }
        }
        Ok(())
    }

    fn collect_bptree_strings(
        &self,
        node_ref: usize,
        nullable: bool,
        depth: usize,
        out: &mut Vec<String>,
    ) -> Result<(), String> {
        if depth > MAX_TREE_DEPTH {
            return Err("Realm StringList B+tree exceeded maximum depth".to_string());
        }
        let node = self.parse_node(node_ref)?;
        if node.is_inner_bptree && node.size >= 3 {
            for i in 1..(node.size - 1) {
                if let Some(child_ref) = self.array_get_ref(&node, i)? {
                    self.collect_bptree_strings(child_ref, nullable, depth + 1, out)?;
                }
            }
        } else {
            let len = self.string_leaf_len(node_ref)?;
            for i in 0..len {
                if let Some(s) = self.read_string_from_node(&node, i, nullable, None)? {
                    out.push(s);
                }
            }
        }
        Ok(())
    }
}
