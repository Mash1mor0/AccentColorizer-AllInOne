use super::*;

// Visual style control constants
const VSCLASS_BUTTON: &str = "Button";
const BP_PUSHBUTTON: i32 = 1;
const BP_RADIOBUTTON: i32 = 2;
const BP_CHECKBOX: i32 = 3;
const BP_GROUPBOX: i32 = 4;

const VSCLASS_COMBOBOX: &str = "ComboBox";
const CP_DROPDOWNBUTTON: i32 = 1;
const CP_DROPDOWNBUTTONLEFT: i32 = 3;

const VSCLASS_EDIT: &str = "Edit";
const EP_EDITBORDER_NOSCROLL: i32 = 6;
const EP_EDITBORDER_HVSCROLL: i32 = 7;

const VSCLASS_TAB: &str = "Tab";
const TABP_TABITEM: i32 = 1;
const TABP_TOPTABITEMBOTHEDGE: i32 = 10;

const VSCLASS_TRACKBAR: &str = "Trackbar";
const TKP_THUMB: i32 = 3;
const TKP_THUMBRIGHT: i32 = 5;

const VSCLASS_LISTBOX: &str = "ListBox";
const LBCP_BORDER_HSCROLL: i32 = 1;
const LBCP_ITEM: i32 = 5;

const VSCLASS_SPIN: &str = "Spin";
const SPNP_UP: i32 = 1;
const SPNP_DOWNHORZ: i32 = 4;


const TP_BUTTON: i32 = 1;
const TP_SPLITBUTTONDROPDOWN: i32 = 6;

const VSCLASS_MONTHCAL: &str = "MonthCal";
const MC_GRIDCELLBACKGROUND: i32 = 1;

pub(super) fn modify_controls(accent_h: f64, win_ver: WindowsVersion) {

    if let Some(t) = ThemeSession::new(VSCLASS_BUTTON) {
        t.modify_style_rounded(BP_PUSHBUTTON, 0, TMT_DIBDATA, accent_h, 8.0);
        for j in 1..=7 {
            t.modify_style(BP_CHECKBOX, 0, j, accent_h);
            t.modify_style(BP_RADIOBUTTON, 0, j, accent_h);
        }
        for j in 1..=3 {
            t.modify_style(BP_GROUPBOX, 0, j, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new(VSCLASS_COMBOBOX) {
        for i in CP_DROPDOWNBUTTON..=CP_DROPDOWNBUTTONLEFT {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new(VSCLASS_EDIT) {
        for i in EP_EDITBORDER_NOSCROLL..=EP_EDITBORDER_HVSCROLL {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new(VSCLASS_TAB) {
        for i in TABP_TABITEM..=TABP_TOPTABITEMBOTHEDGE {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new(VSCLASS_TRACKBAR) {
        for i in TKP_THUMB..=TKP_THUMBRIGHT {
            for j in 1..=7 {
                t.modify_style(i, 0, j, accent_h);
            }
        }
    }

    if let Some(t) = ThemeSession::new(VSCLASS_LISTBOX) {
        for i in LBCP_BORDER_HSCROLL..=LBCP_ITEM {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new(VSCLASS_SPIN) {
        for i in SPNP_UP..=SPNP_DOWNHORZ {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
        }
    }


    // Toolbars
    let toolbars = [
        "Toolbar",
        "ExplorerMenu::Toolbar",
        "Alternate::Toolbar",
        "Communications::Toolbar",
        "InfoPaneToolbar::Toolbar",
    ];
    for tb in toolbars {
        if let Some(t) = ThemeSession::new(tb) {
            for i in TP_BUTTON..=TP_SPLITBUTTONDROPDOWN {
                t.modify_style(i, 1, TMT_DIBDATA, accent_h);
            }
        }
    }

    if let Some(t) = ThemeSession::new("BreadcrumbBar") {
        t.modify_style(1, 0, TMT_DIBDATA, accent_h);
    }

    if let Some(t) = ThemeSession::new("PreviewPane") {
        t.modify_style(1, 1, TMT_DIBDATA, accent_h);
    }

    if let Some(t) = ThemeSession::new("CommandModule") {
        for i in 1..=11 {
            if i != 8 {
                t.modify_style(i, 0, TMT_DIBDATA, accent_h);
                t.modify_style(i, 1, TMT_DIBDATA, accent_h);
            }
        }
    }

    if let Some(t) = ThemeSession::new("BB::Toolbar") {
        for i in 1..=4 {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new("Go::Toolbar") {
        t.modify_style(1, 1, TMT_DIBDATA, accent_h);
    }
    if let Some(t) = ThemeSession::new("InactiveGo::Toolbar") {
        t.modify_style(1, 1, TMT_DIBDATA, accent_h);
    }
    if let Some(t) = ThemeSession::new("MaxGo::Toolbar") {
        t.modify_style(1, 1, TMT_DIBDATA, accent_h);
    }
    if let Some(t) = ThemeSession::new("LVPopup::Toolbar") {
        t.modify_style(1, 1, TMT_DIBDATA, accent_h);
    }
    if let Some(t) = ThemeSession::new("LVPopupBottom::Toolbar") {
        t.modify_style(1, 1, TMT_DIBDATA, accent_h);
    }

    if let Some(t) = ThemeSession::new("InactiveBB::Toolbar") {
        t.modify_style(3, 1, TMT_DIBDATA, accent_h);
        for j in 1..=6 {
            t.modify_style(4, j, j, accent_h);
            t.modify_style(4, j, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new("InactiveBBComposited::Toolbar") {
        for j in 1..=6 {
            t.modify_style(4, j, j, accent_h);
            t.modify_style(4, j, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new("DragDrop") {
        t.modify_style(7, 0, TMT_DIBDATA, accent_h);
        t.modify_style(8, 0, TMT_DIBDATA, accent_h);
    }


    if let Some(t) = ThemeSession::new("PAUSE") {
        for j in 1..=7 {
            t.modify_style(1, 0, j, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new("Tab") {
        for i in 1..=8 {
            t.modify_style(i, 1, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new(VSCLASS_MONTHCAL) {
        for i in 1..=4 {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
            t.modify_style(i, 1, TMT_DIBDATA, accent_h);
        }
        for j in 1..=6 {
            t.modify_style(MC_GRIDCELLBACKGROUND, j, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new("DatePicker") {
        for i in 1..=2 {
            for j in 0..=1 {
                t.modify_style(i, j, 1, accent_h);
                t.modify_style(i, j, TMT_DIBDATA, accent_h);
            }
        }
    }

    if let Some(t) = ThemeSession::new("Rebar") {
        t.modify_style(6, 0, TMT_DIBDATA, accent_h);
        for i in 4..=6 {
            t.modify_style(i, 1, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new("Navbar::Rebar") {
        t.modify_style(6, 0, TMT_DIBDATA, accent_h);
        t.modify_style(6, 1, TMT_DIBDATA, accent_h);
    }

    if let Some(t) = ThemeSession::new("InactiveNavbar::Rebar") {
        t.modify_style(6, 0, TMT_DIBDATA, accent_h);
        t.modify_style(6, 1, TMT_DIBDATA, accent_h);
    }

    if let Some(t) = ThemeSession::new("TreeView") {
        for i in 0..=10 {
            for j in 0..=10 {
                for k in 0..=10 {
                    t.modify_style(i, j, k, accent_h);
                }
            }
        }
    }

    if let Some(t) = ThemeSession::new("Navigation") {
        for i in 0..=10 {
            for j in 0..=10 {
                for k in 0..=10 {
                    t.modify_style(i, j, k, accent_h);
                }
            }
        }
    }

    if let Some(t) = ThemeSession::new("CopyClose") {
        for j in 1..=7 {
            for k in 1..=7 {
                t.modify_style(1, j, k, accent_h);
            }
        }
    }

    if let Some(t) = ThemeSession::new("SearchBox") {
        for j in 1..=7 {
            for k in 1..=7 {
                t.modify_style(2, j, k, accent_h);
            }
        }
    }

    if let Some(t) = ThemeSession::new("SearchBoxComposited::SearchBox") {
        for j in 1..=7 {
            for k in 1..=7 {
                t.modify_style(2, j, k, accent_h);
            }
        }
    }

    if let Some(t) = ThemeSession::new("SearchButton::Toolbar") {
        for j in 1..=7 {
            for k in 1..=7 {
                t.modify_style(3, j, k, accent_h);
                t.modify_style(4, j, k, accent_h);
            }
        }
    }

    if let Some(t) = ThemeSession::new("TaskbandExtendedUI") {
        let (start, end) = if win_ver >= WindowsVersion::Win10 {
            (6, 9)
        } else {
            (8, 11)
        };
        for i in start..=end {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
            t.modify_style(i, 1, TMT_DIBDATA, accent_h);
        }
    }

    if let Some(t) = ThemeSession::new("Menu") {
            t.modify_style_rounded(14, 0, TMT_DIBDATA, accent_h, 8.0);
            t.modify_style_rounded(13, 0, TMT_DIBDATA, accent_h, 8.0);
            t.modify_style_rounded(14, 1, TMT_DIBDATA, accent_h, 8.0);
            t.modify_style_rounded(13, 1, TMT_DIBDATA, accent_h, 8.0);
            t.modify_style_rounded(14, 2, TMT_DIBDATA, accent_h, 8.0);
            t.modify_style_rounded(13, 2, TMT_DIBDATA, accent_h, 8.0);
            t.modify_style_rounded(14, 3, TMT_DIBDATA, accent_h, 8.0);
            t.modify_style_rounded(13, 3, TMT_DIBDATA, accent_h, 8.0);
            t.modify_style(12, 0, TMT_DIBDATA, accent_h);
            t.modify_style(8, 0, TMT_DIBDATA, accent_h);
            t.modify_style(7, 0, TMT_DIBDATA, accent_h);
            for j in 0..=7 {
                for k in 0..=7 {
                    t.modify_style(11, j, k, accent_h);
                }
            }
        }

    // Legacy components
    if let Some(t) = ThemeSession::new("Communications::Rebar") {
        t.modify_style(6, 0, TMT_DIBDATA, accent_h);
    }
    if let Some(t) = ThemeSession::new("StartPanel") {
        t.modify_style(1, 1, TMT_DIBDATA, accent_h);
    }
    if let Some(t) = ThemeSession::new("StartMenu::Toolbar") {
        t.modify_style(10, 1, TMT_DIBDATA, accent_h);
        t.modify_style(12, 1, TMT_DIBDATA, accent_h);
    }
    if let Some(t) = ThemeSession::new("StartPanelPriv") {
        for i in 1..=38 {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
        }
    }
    if let Some(t) = ThemeSession::new("StartPanelComposited::StartPanelPriv") {
        for i in 1..=38 {
            t.modify_style(i, 0, TMT_DIBDATA, accent_h);
        }
    }

    if win_ver < WindowsVersion::Win8 {
        if let Some(t) = ThemeSession::new("TaskDialog") {
            for i in 1..=8 {
                t.modify_style(13, i, TMT_DIBDATA, accent_h);
            }
        }
        if let Some(t) = ThemeSession::new("ScrollBar") {
            for i in 1..=10 {
                for k in 1..=4 {
                    t.modify_style(i, 0, k, accent_h);
                }
            }
        }
        if let Some(t) = ThemeSession::new("AltTab") {
            for i in 1..=11 {
                t.modify_style(i, 0, TMT_DIBDATA, accent_h);
            }
        }
    }

}

pub(super) fn modify_progress(accent_h: f64) {
    if let Some(t) = ThemeSession::new("Progress") {
        t.modify_style(5, 4, TMT_DIBDATA, accent_h);
        for i in 3..=10 {
            t.modify_style(i, 1, TMT_DIBDATA, accent_h);
        }
    }
    if let Some(t) = ThemeSession::new("Indeterminate::Progress") {
        for i in 3..=10 {
            t.modify_style(i, 1, TMT_DIBDATA, accent_h);
        }
    }
    if let Some(t) = ThemeSession::new("AB::AddressBand") {
        t.modify_style(1, 1, TMT_DIBDATA, accent_h);
    }
}

