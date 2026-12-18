
use crate::codec::MAX_SCFAC_BANDS;

#[derive(Clone)]
pub struct MsInfo {
    pub is_present: bool,
    pub ms_used: [bool; MAX_SCFAC_BANDS],
}

impl Default for MsInfo {
    fn default() -> Self {
        Self {
            is_present: false,
            ms_used: [false; MAX_SCFAC_BANDS],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(i32)]
pub enum ElementType {
    Sce = 0,
    Cpe = 1,
    Lfe = 2,
}

#[derive(Clone)]
pub struct ChannelInfo {
    pub tag: i32,
    pub present: bool,
    pub ch_is_left: bool,
    pub paired_ch: i32,
    pub common_window: bool,
    pub element_type: ElementType,
    pub ms_info: MsInfo,
}

impl Default for ChannelInfo {
    fn default() -> Self {
        Self {
            tag: 0,
            present: false,
            ch_is_left: false,
            paired_ch: 0,
            common_window: false,
            element_type: ElementType::Sce,
            ms_info: MsInfo::default(),
        }
    }
}

impl ChannelInfo {
    pub fn assign_elements(channel_info: &mut [ChannelInfo], num_channels: i32, use_lfe: bool) {
        let mut sce_tag = 0i32;
        let mut lfe_tag = 0i32;
        let mut cpe_tag = 0i32;
        let mut num_left = num_channels;

        if num_left != 2 {
            let idx = (num_channels - num_left) as usize;
            channel_info[idx].present = true;
            channel_info[idx].tag = sce_tag;
            sce_tag += 1;
            channel_info[idx].element_type = ElementType::Sce;
            num_left -= 1;
        }

        while num_left > 1 {
            {
                let idx = (num_channels - num_left) as usize;
                channel_info[idx].present = true;
                channel_info[idx].tag = cpe_tag;
                cpe_tag += 1;
                channel_info[idx].common_window = false;
                channel_info[idx].ch_is_left = true;
                channel_info[idx].paired_ch = num_channels - num_left + 1;
                channel_info[idx].element_type = ElementType::Cpe;
                num_left -= 1;
            }
            {
                let idx = (num_channels - num_left) as usize;
                channel_info[idx].present = true;
                channel_info[idx].common_window = false;
                channel_info[idx].ch_is_left = false;
                channel_info[idx].paired_ch = num_channels - num_left - 1;
                channel_info[idx].element_type = ElementType::Cpe;
                num_left -= 1;
            }
        }

        if num_left != 0 {
            let idx = (num_channels - num_left) as usize;
            channel_info[idx].present = true;
            if use_lfe {
                channel_info[idx].tag = lfe_tag;
                lfe_tag += 1;
                channel_info[idx].element_type = ElementType::Lfe;
            } else {
                channel_info[idx].tag = sce_tag;
                sce_tag += 1;
                channel_info[idx].element_type = ElementType::Sce;
            }
        }
        let _ = (sce_tag, lfe_tag, cpe_tag);
    }
}
