//! 现版官网内存兼容快照。空机型列表表示官网暂无数据，不能推断不兼容。
use super::{CompatibleMemory, MemoryCompatibility};

pub(super) fn snapshot() -> MemoryCompatibility {
    let models = [
        (
            "DXP4800",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DS8G16-56SP46C".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP2800",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "HMCG66MEBSA092N".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "HMCG66AGBSA092N AA".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "HMCG66AGBSA092N BA".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "HMCG66AGBSA095N AA".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP480T Plus",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3BB0-CQK0D".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP4800 Plus",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3BB0-CQK0D".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP6800 Plus",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3BB0-CQK0D".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP6800 Pro",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3BB0-CQK0D".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP8800",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3BB0-CQK0D".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP8800 Plus",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3BB0-CQK0D".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP8800 Pro",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3BB0-CQK0D".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP6800",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3BB0-CQK0D".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED516G4800C40D-SBK".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP4800S",
            vec![
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DS8G16-56SP46C".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP4800 Pro",
            vec![
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP6800 Ultra",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP8800 Ultra",
            vec![
                CompatibleMemory {
                    model: "B0DR2PXNMQ".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TED532G5600C46A-SBK".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CQKOL".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R4GA3EB0-CWMOL".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBDAD5S560016G-BAD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "TDS5DSAG08-48TA40C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS08GS5J4".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "NS32GS5JB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BD8-32".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS6-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KVR56S46BS8-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "GSTD516G5600".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KD5BGSA80-56G460A".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CQKOL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4BB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R1GB4PB0-CWM".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3BB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "M425R2GA3PB0-CWM".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "AD5S560032G-B".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS6HA-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "CBD56S46BS8KA-16".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KHFGS5MA8-C".into(),
                    capacity: "16GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "KT8GS5PA4-HL".into(),
                    capacity: "8GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
                CompatibleMemory {
                    model: "Kingbank Technology 32GB.".into(),
                    capacity: "32GB".into(),
                    kind: "DDR5".into(),
                },
            ],
        ),
        (
            "DXP4800 GT",
            vec![
                CompatibleMemory {
                    model: "NTCGD4N32SP-08".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "HMA81GS6CJR8N-VK N0 AC".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "HMA82GS6CJR8N-VK N0AD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "HMA851S6CJR6N-VK N0 AC".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "M471A2K43CB1-CTD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "M471A5244CB0-CTD".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "M471A1G44CB0-CWE".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "AD4S266638G19-B".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "AD4S2666716G19-BGN".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CB16GS2666.C8ET".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CT4G4SFS8266.C8FE".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CT8G4SFS8266.C8FP".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CBD26D4S9S8K1C-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CBD32D4S2S1KC-4".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KVR26S19D8/16-SP".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KVR26S19D8/8-SP".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KVR26S19S6/4-SP".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KH8GS4AE8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KKTFGS4AEF-H".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KT8GS4AE8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KT8GS4AE8-H".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KT8GS4NE8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KTFGS4NEF".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KTQGS4AEF-S".into(),
                    capacity: "32GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "M474A1K43BB1-CTDQ".into(),
                    capacity: "8GB".into(),
                    kind: "".into(),
                },
                CompatibleMemory {
                    model: "M474A1K43DB1-CTDQ".into(),
                    capacity: "8GB".into(),
                    kind: "".into(),
                },
                CompatibleMemory {
                    model: "M474A2K43DB1-CTDQ".into(),
                    capacity: "16GB".into(),
                    kind: "".into(),
                },
                CompatibleMemory {
                    model: "HMA82GS7DJR8N-VK".into(),
                    capacity: "16GB".into(),
                    kind: "".into(),
                },
            ],
        ),
        (
            "DXP2800 GT",
            vec![
                CompatibleMemory {
                    model: "NTCGD4N32SP-08".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "HMA81GS6CJR8N-VK N0 AC".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "HMA82GS6CJR8N-VK N0AD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "HMA851S6CJR6N-VK N0 AC".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "M471A2K43CB1-CTD".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "M471A5244CB0-CTD".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "AD4S266638G19-B".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "AD4S2666716G19-BGN".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CB16GS2666.C8ET".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CT4G4SFS8266.C8FE".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CT8G4SFS8266.C8FP".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CBD26D4S9S8K1C-8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "CBD32D4S2S1KC-4".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KVR26S19D8/16-SP".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KVR26S19D8/8-SP".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KVR26S19S6/4-SP".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KH8GS4AE8".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KKTFGS4AEF-H".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KTFGS4NEF".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "KTQGS4AEF-S".into(),
                    capacity: "32GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "M474A1K43BB1-CTDQ".into(),
                    capacity: "8GB".into(),
                    kind: "".into(),
                },
                CompatibleMemory {
                    model: "M474A1K43DB1-CTDQ".into(),
                    capacity: "8GB".into(),
                    kind: "".into(),
                },
                CompatibleMemory {
                    model: "M474A2K43DB1-CTDQ".into(),
                    capacity: "16GB".into(),
                    kind: "".into(),
                },
                CompatibleMemory {
                    model: "HMA82GS7DJR8N-VK".into(),
                    capacity: "16GB".into(),
                    kind: "".into(),
                },
            ],
        ),
        (
            "DH2600",
            vec![
                CompatibleMemory {
                    model: "DDR4-2666 16GB".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 8GB".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 16GB.".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
            ],
        ),
        ("DH2300", vec![]),
        ("DH4300 Plus", vec![]),
        ("iDX6011 Pro", vec![]),
        ("DX4700", vec![]),
        ("DX4700+", vec![]),
        (
            "DX4600 Pro",
            vec![
                CompatibleMemory {
                    model: "DDR4-2666 16GB".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 8GB".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 16GB.".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 4GB".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 8GB.".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
            ],
        ),
        (
            "DX4600+",
            vec![
                CompatibleMemory {
                    model: "DDR4-2666 16GB".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 8GB".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 16GB.".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 4GB".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 8GB.".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
            ],
        ),
        (
            "DX4600",
            vec![
                CompatibleMemory {
                    model: "DDR4-2666 16GB".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 8GB".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 16GB.".into(),
                    capacity: "16GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 4GB".into(),
                    capacity: "4GB".into(),
                    kind: "DDR4".into(),
                },
                CompatibleMemory {
                    model: "DDR4-2666 8GB.".into(),
                    capacity: "8GB".into(),
                    kind: "DDR4".into(),
                },
            ],
        ),
    ]
    .into_iter()
    .map(|(model, entries)| (model.into(), entries))
    .collect();
    MemoryCompatibility {
        source_url: "https://www.ugnas.com/compatible".into(),
        collected_on: "2026-10-13".into(),
        models,
    }
}
