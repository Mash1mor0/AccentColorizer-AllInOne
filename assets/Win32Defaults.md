# Win32 defaults

Win32Defaults.bin contains both light and dark reference profiles in one file.
Both were read on Windows 11 build 26300.10253 without modifying theme resources.
The colors were normalized to the standard Windows blue palette (#0078D4 for
highlight/menu highlight and #0066CC for hot tracking).

Light: 15,013 resource entries, 209 unique BGRA arrays.
Dark: 14,741 resource entries, 210 unique BGRA arrays.
12,456 matching identifiers and dimensions have identical pixels; 2,217 differ;
340 occur only in the light capture and 68 only in the dark capture.
The executable chooses the current application theme profile. On other builds,
resources that differ from the reference are backed up locally before edits.
The local protected profile is keyed by Windows build and application theme to
avoid restoring incompatible resources.

Format: 8-byte magic (ASCII ACWDv2 plus two zero bytes),
little-endian u32 length of the light profile, then light and dark bincode profiles.
Each profile consists of five COLORREF colors, deduplicated BGRA arrays and a
map from logical resource identifiers/dimensions to pixel array indexes.
Windows-derived resource data retains the rights of its respective owners.
No user-specific paths, account names, or custom accent settings are included.
SHA-256: 09F963BC3DAE05E0BA5BF7248E8B912A11F46E29E19BA2E3DFF1246A34D7B986
