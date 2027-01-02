//! The interface's icons: OpenCode's (thin lines, square corners), and for what it has none of,
//! Keyline Icons' sharp set, its lines drawn as thin. Both are drawn for 16 points.
//!
//! Keyline Icons (https://github.com/keyline-icons/keyline-icons):
//!
//! MIT License, Copyright (c) 2026 Keyline Icons. Permission is hereby granted, free of charge, to
//! any person obtaining a copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including without limitation the
//! rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the
//! Software, and to permit persons to whom the Software is furnished to do so, subject to the
//! following conditions: the above copyright notice and this permission notice shall be included
//! in all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS",
//! WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
//! OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
//! THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
//! IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
//! SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

use rune::Icon;

pub use rune_theme_opencode::icons::{
    APPEARANCE, ARROW_LEFT as BACK, BULLET_LIST as FINDINGS, CHEVRON_DOWN, CLOSE, COMMENT as ASK, DOWNLOAD as DROP, FOLDER, FOLDER as LIBRARY, FOLDER_ADD_LEFT as OPEN, INFO,
    KEYBOARD, LAYOUT_LEFT as SIDEBAR, MAGNIFYING_GLASS as SEARCH, OUTLINE_PHOTO as SLIDE, OUTLINE_SHARE as EXPORT, PLUS, RESET as UNDO, SLIDERS as DISPLAY,
    SPLIT as COMPARE,
};

/// OpenCode's `grid-plus` with a fourth square for its plus: the library, a grid of slides.
pub static GRID: Icon = Icon {
    name: "grid",
    view: 16.0,
    body: r##"<path d="M6.66667 9.33203V13.9987H2V9.33203H6.66667ZM13.9948 9.33203V13.9987H9.32812V9.33203H13.9948ZM6.66667 2V6.66667H2V2H6.66667ZM13.9948 2V6.66667H9.32812V2H13.9948Z" stroke="currentColor" stroke-miterlimit="10" stroke-linecap="square"/>"##,
};

const fn keyline(name: &'static str, body: &'static str) -> Icon {
    Icon { name, view: 24.0, body }
}

pub static PAN: Icon = keyline("hand-open-sharp", r##"<path fill="none" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5" d="M11.0991 8.384L10.6566 4.586C10.485 3.7192 9.6065 3.1464 8.6906 3.3042C7.771 3.4625 7.1611 4.2971 7.3283 5.1682L8.434 13.6532C8.469 13.9211 8.1257 14.0793 7.924 13.8883L5.4898 11.5822C4.9857 11.1046 4.1909 11.0423 3.6108 11.4349C2.987 11.8571 2.8147 12.6647 3.2165 13.2832L4.9181 15.9026C8.5408 22.1944 12.7674 22.1944 15.1826 21.9082C19.6629 21.1366 20.9836 16.7211 20.998 13.49C21.001 13.3014 21.0001 9.7027 20.9988 7.027C20.9984 6.2092 20.2972 5.5474 19.4323 5.5474C18.5672 5.5474 17.8658 6.2106 17.8658 7.0287L17.8658 7.7302M11.0991 8.384L11.3339 11.4658M11.0991 8.384L10.8717 3.6524C10.8311 2.8082 11.5 2.0831 12.3901 2.0066C13.3264 1.9261 14.1488 2.5916 14.2093 3.4789L14.3364 5.3415M18.0397 11.9361L17.8658 7.7302L17.7633 5.1763C17.7274 4.2835 16.9351 3.5861 15.9908 3.6162C15.0234 3.6471 14.2746 4.4281 14.3364 5.3415M14.3364 5.3415L14.7668 11.6511"/>"##);
pub static MEASURE: Icon = keyline("ruler-sharp", r##"<path fill="none" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5" d="M4.929 13.414L8.465 16.95M7.757 10.586L10.232 13.061M10.586 7.757L14.121 11.293M13.414 4.929L15.889 7.404M2 16.343L16.343 2L22 7.657L7.657 22L2 16.343Z"/>"##);
pub static CELLS: Icon = keyline("bubbles-sharp", r##"<path fill="none" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5" d="M13.031 15.969C11.32 15.74 10 14.274 10 12.5C10 10.567 11.567 9 13.5 9C15.274 9 16.74 10.32 16.969 12.031M16.969 12.031C17.143 12.011 17.32 12 17.5 12C19.985 12 22 14.015 22 16.5C22 18.985 19.985 21 17.5 21C15.015 21 13 18.985 13 16.5C13 16.32 13.011 16.143 13.031 15.969C13.273 13.908 14.908 12.273 16.969 12.031ZM9 5.5C9 4.119 7.881 3 6.5 3C5.119 3 4 4.119 4 5.5C4 6.881 5.119 8 6.5 8C7.881 8 9 6.881 9 5.5ZM6 14C6 12.895 5.105 12 4 12C2.895 12 2 12.895 2 14C2 15.105 2.895 16 4 16C5.105 16 6 15.105 6 14Z"/>"##);
pub static MARK: Icon = keyline("map-pin-sharp", r##"<path fill="none" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5" d="M17.9628 15.3333L12 22L6.0372 15.3333C4.7253 13.8666 4 11.9678 4 10C4 5.5817 7.5817 2 12 2C16.4183 2 20 5.5817 20 10C20 11.9678 19.2747 13.8666 17.9628 15.3333ZM15 10C15 11.6569 13.6569 13 12 13C10.3431 13 9 11.6569 9 10C9 8.3431 10.3431 7 12 7C13.6569 7 15 8.3431 15 10Z"/>"##);
pub static OUTLINE: Icon = keyline("square-dashed-sharp", r##"<path fill="none" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5" d="M3 7L3 3L7 3M9.5 3L14.5 3M17 3L21 3L21 7M21 9.5L21 14.5M21 17L21 21L17 21M14.5 21L9.5 21M7 21L3 21L3 17M3 14.5L3 9.5"/>"##);
pub static MINIMAP: Icon = keyline("picture-in-picture-sharp", r##"<path fill="none" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5" d="M22 9L22 4L2 4L2 20L9 20M12 12L22 12L22 20L12 20L12 12Z"/>"##);
pub static LINK: Icon = keyline("link-sharp", r##"<path fill="none" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5" d="M8.4812 18.1454L8.1883 18.4383C7.5084 19.1181 6.5864 19.5 5.625 19.5C4.6636 19.5 3.7416 19.1181 3.0617 18.4383C2.3819 17.7584 2 16.8364 2 15.875C2 14.9136 2.3819 13.9916 3.0617 13.3117L8.1867 8.1867C8.8666 7.5069 9.7886 7.125 10.75 7.125C11.7114 7.125 12.6334 7.5069 13.3133 8.1867C13.9931 8.8666 14.375 9.7886 14.375 10.75C14.375 11.7114 13.9931 12.6334 13.3133 13.3133L13.0204 13.6062M15.5188 5.8546L15.8117 5.5617C16.4916 4.8819 17.4136 4.5 18.375 4.5C19.3364 4.5 20.2584 4.8819 20.9383 5.5617C21.6181 6.2416 22 7.1636 22 8.125C22 9.0864 21.6181 10.0084 20.9383 10.6883L15.8133 15.8133C15.1334 16.4931 14.2114 16.875 13.25 16.875C12.2886 16.875 11.3666 16.4931 10.6867 15.8133C10.0069 15.1334 9.625 14.2114 9.625 13.25C9.625 12.2886 10.0069 11.3666 10.6867 10.6867L10.9796 10.3938"/>"##);
