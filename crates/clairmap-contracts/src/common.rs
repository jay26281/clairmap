//! 各契约共用的基础类型。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 混合逻辑时钟（HLC）时间戳，用于跨端排序（见 docs/specs/sync.md 第 3 节）。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct Hlc {
    /// Unix 毫秒时间。
    pub wall_ms: u64,
    /// 同一毫秒内的逻辑计数。
    pub counter: u32,
}

/// 打包范围：`wall_ms` 不超过 2^47−1，`counter` 不超过 65535（ADR-0027 第 2 条）。
/// 结构本身不变，范围只在存储编码（[`Hlc::pack`]）与接收对端时间戳时校验。
impl Hlc {
    /// 逻辑计数占用的低位数。
    pub const COUNTER_BITS: u32 = 16;
    /// `counter` 上限（含）。
    pub const COUNTER_MAX: u32 = (1 << Self::COUNTER_BITS) - 1;
    /// `wall_ms` 上限（含），约公元 6429 年；此时打包值恰为 `i64::MAX`。
    pub const WALL_MS_MAX: u64 = (1 << 47) - 1;

    /// 校验两个分量都在可打包范围内。
    pub fn validate(&self) -> Result<(), HlcRangeError> {
        if self.wall_ms > Self::WALL_MS_MAX {
            return Err(HlcRangeError::WallMsTooLarge {
                wall_ms: self.wall_ms,
            });
        }
        if self.counter > Self::COUNTER_MAX {
            return Err(HlcRangeError::CounterTooLarge {
                counter: self.counter,
            });
        }
        Ok(())
    }

    /// 打包为非负 `i64`：`(wall_ms << 16) | counter`。打包值的数值顺序与 `Hlc` 的顺序一致。
    pub fn pack(self) -> Result<i64, HlcRangeError> {
        self.validate()?;
        let packed = (self.wall_ms << Self::COUNTER_BITS) | u64::from(self.counter);
        i64::try_from(packed).map_err(|_| HlcRangeError::WallMsTooLarge {
            wall_ms: self.wall_ms,
        })
    }

    /// 从打包值还原；负数视为非法。
    pub fn unpack(packed: i64) -> Result<Self, HlcRangeError> {
        let bits = u64::try_from(packed).map_err(|_| HlcRangeError::NegativePacked)?;
        Ok(Self {
            wall_ms: bits >> Self::COUNTER_BITS,
            counter: (bits & u64::from(Self::COUNTER_MAX)) as u32,
        })
    }
}

/// HLC 超出可打包范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlcRangeError {
    /// `wall_ms` 超过 [`Hlc::WALL_MS_MAX`]。
    WallMsTooLarge {
        /// 越界的毫秒值。
        wall_ms: u64,
    },
    /// `counter` 超过 [`Hlc::COUNTER_MAX`]。
    CounterTooLarge {
        /// 越界的计数值。
        counter: u32,
    },
    /// 打包值为负数。
    NegativePacked,
}

impl std::fmt::Display for HlcRangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WallMsTooLarge { wall_ms } => {
                write!(f, "HLC 的 wall_ms 超出上限 {}：{wall_ms}", Hlc::WALL_MS_MAX)
            }
            Self::CounterTooLarge { counter } => {
                write!(f, "HLC 的 counter 超出上限 {}：{counter}", Hlc::COUNTER_MAX)
            }
            Self::NegativePacked => f.write_str("HLC 打包值不能为负数"),
        }
    }
}

impl std::error::Error for HlcRangeError {}

/// 可同步记录的元数据（ARC-009）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordMeta {
    /// 创建该记录的客户端 ID。
    pub created_by: String,
    /// 创建时的 HLC 时间戳。
    pub created_at: Hlc,
    /// 最后修改该记录的客户端 ID；同一 HLC 时据此裁决（ADR-0027 第 1 条）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
    /// 最后修改时的 HLC 时间戳。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Hlc>,
    /// 墓碑标记：删除只置此标记，不物理删除。
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
}

/// 块文本内的区间：UTF-8 字节偏移，左闭右开（见 docs/specs/ir.md 第 6 节）。
/// 会出现在 worker 与插件的输出里，拒绝未知字段（SBX-006）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Span {
    /// 起始字节偏移（含）。
    pub start: u32,
    /// 结束字节偏移（不含）。
    pub end: u32,
}

/// 证据：指向"文档 — 块 — 区间"。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Evidence {
    /// 文档 ID。
    pub document_id: String,
    /// 块 ID。
    pub block_id: String,
    /// 块文本内的区间；缺省表示整个块。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
}

/// 严重度。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// 提示。
    Info,
    /// 低。
    Low,
    /// 中。
    Medium,
    /// 高。
    High,
    /// 严重。
    Critical,
}

/// 数字签名。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Signature {
    /// 签名算法，v1 为 `ed25519`。
    pub algorithm: String,
    /// 签名密钥的标识（公钥指纹）。
    pub key_id: String,
    /// base64 编码的签名值。
    pub value: String,
}

/// 供 `skip_serializing_if` 使用。
pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

/// 供 `#[serde(default = ...)]` 使用。
pub(crate) fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 确定性伪随机数，避免为测试引入依赖。
    fn xorshift(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    fn random_hlc(state: &mut u64) -> Hlc {
        Hlc {
            wall_ms: xorshift(state) & Hlc::WALL_MS_MAX,
            counter: (xorshift(state) & u64::from(Hlc::COUNTER_MAX)) as u32,
        }
    }

    #[test]
    fn arc_009_hlc_pack_unpack_roundtrip() {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        for _ in 0..20_000 {
            let hlc = random_hlc(&mut state);
            let packed = hlc.pack().expect("范围内的 HLC 应能打包");
            assert!(packed >= 0, "打包值必须非负");
            assert_eq!(Hlc::unpack(packed), Ok(hlc));
        }
        // 边界值
        for hlc in [
            Hlc {
                wall_ms: 0,
                counter: 0,
            },
            Hlc {
                wall_ms: 0,
                counter: Hlc::COUNTER_MAX,
            },
            Hlc {
                wall_ms: Hlc::WALL_MS_MAX,
                counter: 0,
            },
            Hlc {
                wall_ms: Hlc::WALL_MS_MAX,
                counter: Hlc::COUNTER_MAX,
            },
        ] {
            assert_eq!(Hlc::unpack(hlc.pack().unwrap()), Ok(hlc));
        }
        // 编码形态固定为 (wall_ms << 16) | counter
        assert_eq!(
            Hlc {
                wall_ms: 1,
                counter: 2
            }
            .pack(),
            Ok(65_538)
        );
    }

    #[test]
    fn arc_009_hlc_pack_preserves_order() {
        let mut state = 0x0123_4567_89AB_CDEF_u64;
        for _ in 0..20_000 {
            let a = random_hlc(&mut state);
            let b = random_hlc(&mut state);
            assert_eq!(a.cmp(&b), a.pack().unwrap().cmp(&b.pack().unwrap()));
        }
        // 计数用尽的相邻值：打包值恰好相差 1
        let last_of_ms = Hlc {
            wall_ms: 7,
            counter: Hlc::COUNTER_MAX,
        };
        let first_of_next = Hlc {
            wall_ms: 8,
            counter: 0,
        };
        assert!(last_of_ms < first_of_next);
        assert_eq!(
            first_of_next.pack().unwrap() - last_of_ms.pack().unwrap(),
            1
        );
    }

    #[test]
    fn arc_009_hlc_pack_max_is_i64_max() {
        let max = Hlc {
            wall_ms: Hlc::WALL_MS_MAX,
            counter: Hlc::COUNTER_MAX,
        };
        assert_eq!(max.pack(), Ok(i64::MAX));
        assert_eq!(Hlc::unpack(i64::MAX), Ok(max));
    }

    #[test]
    fn arc_009_hlc_pack_rejects_out_of_range() {
        let wall = Hlc {
            wall_ms: Hlc::WALL_MS_MAX + 1,
            counter: 0,
        };
        assert_eq!(
            wall.pack(),
            Err(HlcRangeError::WallMsTooLarge {
                wall_ms: Hlc::WALL_MS_MAX + 1
            })
        );
        assert_eq!(
            Hlc {
                wall_ms: u64::MAX,
                counter: 0
            }
            .validate(),
            Err(HlcRangeError::WallMsTooLarge { wall_ms: u64::MAX })
        );
        let counter = Hlc {
            wall_ms: 1,
            counter: Hlc::COUNTER_MAX + 1,
        };
        assert_eq!(
            counter.pack(),
            Err(HlcRangeError::CounterTooLarge { counter: 65_536 })
        );
        assert_eq!(
            Hlc {
                wall_ms: 1,
                counter: u32::MAX
            }
            .validate(),
            Err(HlcRangeError::CounterTooLarge { counter: u32::MAX })
        );
        assert_eq!(
            Hlc {
                wall_ms: 1,
                counter: 1
            }
            .validate(),
            Ok(())
        );
        // 错误信息可读，且不含任何用户数据
        assert!(!wall.pack().unwrap_err().to_string().is_empty());
    }

    #[test]
    fn arc_009_hlc_unpack_rejects_negative() {
        assert_eq!(Hlc::unpack(-1), Err(HlcRangeError::NegativePacked));
        assert_eq!(Hlc::unpack(i64::MIN), Err(HlcRangeError::NegativePacked));
        assert_eq!(
            Hlc::unpack(0),
            Ok(Hlc {
                wall_ms: 0,
                counter: 0
            })
        );
    }

    #[test]
    fn arc_009_hlc_json_shape_is_unchanged() {
        // 契约里的 Hlc 结构不变（ADR-0027 第 2 条）：仍是 wall_ms + counter 两个字段。
        let hlc = Hlc {
            wall_ms: 1_800_000_000_000,
            counter: 3,
        };
        let json = serde_json::to_value(hlc).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "wall_ms": 1_800_000_000_000_u64, "counter": 3 })
        );
        assert_eq!(serde_json::from_value::<Hlc>(json).unwrap(), hlc);
    }

    fn sample_meta() -> RecordMeta {
        RecordMeta {
            created_by: "client-a".to_string(),
            created_at: Hlc {
                wall_ms: 10,
                counter: 0,
            },
            updated_by: None,
            updated_at: None,
            deleted: false,
        }
    }

    #[test]
    fn arc_009_record_meta_updated_by_is_optional() {
        // 旧数据没有 updated_by：照常反序列化，字段为 None。
        let old = serde_json::json!({
            "created_by": "client-a",
            "created_at": { "wall_ms": 10, "counter": 0 },
            "updated_at": { "wall_ms": 20, "counter": 1 }
        });
        let meta: RecordMeta = serde_json::from_value(old).unwrap();
        assert_eq!(meta.updated_by, None);
        assert_eq!(
            meta.updated_at,
            Some(Hlc {
                wall_ms: 20,
                counter: 1
            })
        );

        // None 时不输出该字段，保持旧消息的形态。
        let json = serde_json::to_value(sample_meta()).unwrap();
        assert!(json.get("updated_by").is_none());
        assert!(json.get("updated_at").is_none());
    }

    #[test]
    fn arc_009_record_meta_updated_by_roundtrips() {
        let meta = RecordMeta {
            updated_by: Some("client-b".to_string()),
            updated_at: Some(Hlc {
                wall_ms: 20,
                counter: 1,
            }),
            deleted: true,
            ..sample_meta()
        };
        let json = serde_json::to_value(&meta).unwrap();
        assert_eq!(json["updated_by"], "client-b");
        assert_eq!(serde_json::from_value::<RecordMeta>(json).unwrap(), meta);
    }
}
