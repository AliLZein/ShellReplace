//! 常见右键菜单扩展（ContextMenuHandlers）的 CLSID → 功能说明表（中文 / English）。
//!
//! ┌──────────────────────────── 开发者维护说明 ────────────────────────────┐
//! │ 1. 每行一条：`("{CLSID}", "中文功能说明", "English description"),`。       │
//! │ 2. CLSID 统一写成带花括号的大写 8-4-4-4-12 形式，例如                      │
//! │    `{23170F69-40C1-278A-1000-000100020000}`；查找时不区分大小写。          │
//! │ 3. 新条目按分组追加到对应小节末尾；同一 CLSID 只能出现一次（测试会检查）。 │
//! │ 4. 说明写“它能做什么”，例如“7-Zip：压缩/解压子菜单”，不要只写软件名。      │
//! │ 5. 未收录的 CLSID 不显示功能行；可在本文件补充。                            │
//! │ 6. 语言：简体中文 / 繁体中文显示中文，其余语言显示英文（与 `t!` 的回退一致）。│
//! │ 7. 想核对某 CLSID 属于哪个菜单：`reg query "HKCR\CLSID\{...}"` 或用          │
//! │    ShellExView 按 Type=Context Menu 筛选，或在右键菜单设置页展开该项查看     │
//! │    DLL/EXE 与注册表键。                                                   │
//! └───────────────────────────────────────────────────────────────────────┘
//!
//! 本文件是纯数据表（ADR-0001 对数据表的行数豁免以测试与审查为准），其余逻辑在 `menu.rs` 与 `menu/detail.rs`。

/// 查找 CLSID 对应的功能说明（简体/繁体中文用中文，其余语言用英文）。
pub(super) fn describe(clsid: &str) -> Option<&'static str> {
    let (_, zh, en) = KNOWN.iter().find(|(id, ..)| id.eq_ignore_ascii_case(clsid))?;
    Some(if matches!(lang!(), winrust_common::Lang::Zh | winrust_common::Lang::ZhTw) { zh } else { en })
}

/// 数据表：`(CLSID, 中文功能说明, English description)`。修改时请同步上面的说明并保持一行一条。
pub(super) const KNOWN: &[(&str, &str, &str)] = &[
    // ── Windows 系统功能 ────────────────────────────────────────────────
    ("{09799AFB-AD67-11D1-ABCD-00C04FC30936}", "打开方式：选择用哪个程序打开所选文件", "Open with: choose which program opens the selected file"),
    ("{F81E9010-6EA4-11CE-A7FF-00AA003CA9F6}", "共享（授予访问权限）：传统文件共享菜单", "Share (Give access to): classic file sharing menu"),
    ("{E2BF9676-5F8F-435C-97EB-11607A5BEDF7}", "共享（ModernSharing）：就近共享/应用共享面板", "Share (ModernSharing): Nearby Share / app sharing panel"),
    ("{A470F8CF-A1E8-4F65-8335-227475AA5C46}", "加密（EFS）：加密或解密文件/文件夹", "Encrypt (EFS): encrypt or decrypt files/folders"),
    ("{E61BF828-5E63-4287-BEF1-60B1A4FDE0E3}", "工作文件夹（Work Folders）：管理与同步工作文件夹", "Work Folders: manage and sync work folders"),
    ("{CB3D0F55-BC2C-4C1A-85ED-23ED75B5106B}", "OneDrive 文件同步：共享、保留在设备上、释放空间、在线查看", "OneDrive file sync: share, keep on device, free up space, view online"),
    ("{596AB062-B4D2-4215-9F74-E9109B0A8153}", "还原以前的版本：从还原点或文件历史记录恢复", "Restore previous versions: recover from restore points or File History"),
    ("{3DAD6C5D-2167-4CAE-9914-F99E41C12CFA}", "包含到库中：把文件夹加入媒体库", "Include in library: add the folder to a library"),
    ("{7BA4C740-9E81-11CF-99D3-00AA004AE837}", "发送到：发送到桌面、压缩文件夹、邮件等位置", "Send to: send to Desktop, compressed folder, mail and more"),
    ("{470C0EBD-5D73-4D58-9CED-E91E22E23282}", "固定到“开始”：将程序或文件固定到开始屏幕", "Pin to Start: pin a program or file to Start"),
    ("{A2A9545D-A0C2-42B4-9708-A0B2BADD77C8}", "附到“开始”菜单（旧版 Windows）", "Pin to Start menu (legacy Windows)"),
    ("{90AA3A4E-1CBA-4233-B8BB-535773D48449}", "固定到任务栏", "Pin to taskbar"),
    ("{09A47860-11B0-4DA5-AFA5-26D86198A780}", "Microsoft Defender：使用 Defender 扫描所选项目", "Microsoft Defender: scan the selection with Defender"),
    ("{7AD84985-87B4-4A16-BE58-8B72A5B390F7}", "播放到设备（Cast to Device）：投屏到 DLNA/无线显示设备", "Cast to Device: cast to a DLNA / wireless display device"),
    ("{FFF2A43C-56B9-4BF5-9A79-CC6D4285608A}", "向左/向右旋转图片（资源管理器图片旋转）", "Rotate left/right picture (Explorer image rotation)"),
    ("{C2FBB630-2971-11D1-A18C-00C04FD75D13}", "复制到文件夹：把所选文件复制到指定文件夹", "Copy to folder: copy the selection to a folder"),
    ("{C2FBB631-2971-11D1-A18C-00C04FD75D13}", "移动到文件夹：把所选文件移动到指定文件夹", "Move to folder: move the selection to a folder"),
    ("{BD472F60-27FA-11CF-B8B4-444553540000}", "压缩为 ZIP 文件（Windows 压缩文件夹）", "Compress to ZIP file (compressed folder)"),
    ("{D969A300-E7FF-11D0-A93B-00A0C90F2719}", "新建菜单：右键菜单里的“新建”子菜单", "New menu: the New submenu of the context menu"),
    ("{86CA1AA0-34AA-4E8B-A509-50C905BAE2A2}", "Windows 11 新式右键菜单引擎（Windows.UI.FileExplorer）", "Windows 11 modern context menu engine (Windows.UI.FileExplorer)"),
    ("{51668040-5E31-4023-BBE3-149163BD80F1}", "Windows 11 新式右键菜单引擎（26H2 更新版）", "Windows 11 modern context menu engine (26H2 update)"),
    ("{9F156763-7844-4DC4-B2B1-901F640F5155}", "在终端中打开（Windows Terminal）", "Open in Terminal (Windows Terminal)"),
    ("{776DBC8D-7347-478C-8D71-791E12EF49D8}", "使用 Skype 共享", "Share with Skype"),
    ("{59099400-57FF-11CE-BD94-0020AF85B590}", "复制磁盘（软盘复制，旧功能）", "Copy disk (floppy copy, legacy)"),
    ("{85BBD920-42A0-1069-A2E4-08002B30309D}", "公文包菜单（BriefcaseMenu，旧功能）", "Briefcase menu (legacy)"),
    ("{6B9228DA-9C15-419E-856C-19E768A13BDC}", "Windows 桌面小工具（旧功能）", "Windows desktop gadgets (legacy)"),

    // ── 显卡与驱动 ──────────────────────────────────────────────────────
    ("{A929C4CE-FD36-4270-B4F5-34ECAC5BD63C}", "NVIDIA：用图形处理器运行", "NVIDIA: Run with graphics processor"),
    ("{E97DEC16-A50D-49BB-AE24-CF682282E08D}", "NVIDIA：更改 OpenGL 渲染 GPU", "NVIDIA: Change OpenGL rendering GPU"),
    ("{3D1975AF-48C6-4F8E-A182-BE0E08FA86A9}", "NVIDIA 控制面板", "NVIDIA Control Panel"),
    ("{9B5F5829-A529-4B12-814A-E81BCB8D93FC}", "英特尔® 显卡设置", "Intel Graphics Settings"),
    ("{3AB1675A-CCFF-11D2-8B20-00A0C93CB1F4}", "英特尔® 显卡设置（旧版）", "Intel Graphics Settings (legacy)"),
    ("{5E2121EE-0300-11D4-8D3B-444553540000}", "AMD 显卡控制面板", "AMD graphics control panel"),

    // ── 压缩与解压工具 ──────────────────────────────────────────────────
    ("{23170F69-40C1-278A-1000-000100020000}", "7-Zip：解压/压缩子菜单（提取到、添加到压缩包、测试、CRC SHA 等）", "7-Zip: extract/compress submenu (Extract to, Add to archive, Test, CRC SHA…)"),
    ("{B41DB860-64E4-11D2-9906-E49FADC173CA}", "WinRAR（64 位）：解压/压缩子菜单（解压到、添加到压缩文件、压缩并邮寄等）", "WinRAR (64-bit): extract/compress submenu (Extract to, Add to archive, Compress and email…)"),
    ("{B41DB860-8EE4-11D2-9906-E49FADC173CA}", "WinRAR（32 位）：解压/压缩子菜单", "WinRAR (32-bit): extract/compress submenu"),
    ("{E0D79304-84BE-11CE-9641-444553540000}", "WinZip：压缩/解压与分享子菜单", "WinZip: compress/extract and share submenu"),
    ("{5B69A6B4-393B-459C-8EBB-214237A9E7AC}", "Bandizip：解压/压缩子菜单（解压到此处、压缩到…等）", "Bandizip: extract/compress submenu (Extract here, Compress to…)"),
    ("{9179176E-B763-3200-8500-BB1B90B3D5DE}", "360压缩：压缩/解压子菜单", "360 Zip: compress/extract submenu"),
    ("{B1832224-9F22-4965-A6E8-E6A6E3C4FDF7}", "52好压：压缩/解压子菜单", "52 Haozip: compress/extract submenu"),
    ("{5FED836A-C96C-4D88-A91E-F63F07726585}", "2345好压：压缩/解压子菜单", "2345 Haozip: compress/extract submenu"),
    ("{6ADF19E3-77A3-4395-ADB4-9FD7D351EB3E}", "快压：压缩/解压子菜单", "KuaiZip: compress/extract submenu"),
    ("{903D855A-D671-4A8E-A592-9168755917DB}", "快压：压缩/解压子菜单（另一版本）", "KuaiZip: compress/extract submenu (another version)"),
    ("{ACF03765-1658-485F-9615-FE03C372FB8C}", "微压：压缩/解压子菜单", "WeiZip: compress/extract submenu"),
    ("{DD847E93-86DF-4D75-A421-46D29228F6DA}", "极光压缩：压缩/解压子菜单", "Aurora Zip: compress/extract submenu"),
    ("{5E3B6EA4-DE96-464F-BB86-5587969F4C62}", "万能压缩：压缩/解压子菜单", "Universal Zip: compress/extract submenu"),
    ("{9175E343-1C41-4490-B178-14F36504F07E}", "160压缩：压缩/解压子菜单", "160 Zip: compress/extract submenu"),
    ("{5E3CA55C-D9F3-4D1C-8B94-AD192B0F7C16}", "速压：压缩/解压子菜单", "SuZip: compress/extract submenu"),
    ("{02E77C8D-2798-441E-8E6D-0C2ED9FE206E}", "简压缩：压缩/解压子菜单", "JianZip: compress/extract submenu"),
    ("{5C551008-A347-4DB3-AF48-014076FD2B46}", "极速压缩：压缩/解压子菜单", "Jisu Zip: compress/extract submenu"),
    ("{0A4861A5-448A-48B4-812A-CF71A07A674F}", "6789压缩：压缩/解压子菜单", "6789 Zip: compress/extract submenu"),
    ("{7522B611-F22B-4F24-9CE4-3ECBBA85C126}", "CoffeeZip：压缩/解压子菜单", "CoffeeZip: compress/extract submenu"),
    ("{AA7F8063-F898-44D0-B147-8A6E9891E32E}", "布丁压缩：压缩/解压子菜单", "Pudding Zip: compress/extract submenu"),
    ("{9B8DFF9D-0CB2-4100-8F21-C6DD6CE01141}", "布丁压缩：压缩/解压子菜单（另一组件）", "Pudding Zip: compress/extract submenu (another component)"),
    ("{D81A0ED9-6C47-417B-B298-4EBD813CABD0}", "极客压缩：压缩/解压子菜单", "Geek Zip: compress/extract submenu"),
    ("{E677C7AD-2B66-4539-AA29-3771A1CFEDA9}", "jZip：压缩/解压子菜单", "jZip: compress/extract submenu"),
    ("{A6630968-27DC-8DB8-9BCE-E12B3198A9B1}", "WinArchiver：压缩/解压与挂载镜像子菜单", "WinArchiver: compress/extract and mount image submenu"),
    ("{1532B32D-3A75-4A4D-9B38-5A6000EA7045}", "FreeArc：压缩/解压子菜单", "FreeArc: compress/extract submenu"),
    ("{AD392E40-428C-459F-961E-9B147782D099}", "UltraISO：用 UltraISO 打开/刻录镜像", "UltraISO: open or burn images"),
    ("{BE86F80B-EB1A-45B4-B4B6-4B12D302B6BC}", "AntZip：压缩/解压子菜单", "AntZip: compress/extract submenu"),
    ("{9D731A0B-89E4-44E2-A6A4-3B05C80D562C}", "i-Zip：压缩/解压子菜单", "i-Zip: compress/extract submenu"),
    ("{00000000-B39D-4CB2-85F6-6E055D3B9A96}", "压缩包扩展：在此窗口中打开压缩包", "Archive extension: open archive in this window"),
    ("{9EE0C3EF-C379-4FED-B2A8-651BB61F5C0F}", "压缩包扩展：打开为文件夹", "Archive extension: open as folder"),
    ("{9EE0C3EF-C379-4FED-B2A8-651BB61F5C0E}", "压缩包扩展：压缩并邮寄", "Archive extension: compress and email"),
    ("{59624DCD-DE34-4E3B-ABE4-F40DAFA1F2E0}", "TC4Shell：压缩包浏览与解压子菜单", "TC4Shell: browse and extract archives submenu"),

    // ── 杀毒与安全工具 ──────────────────────────────────────────────────
    ("{18A3E590-F219-4105-9079-93DAFA51B9D6}", "火绒安全：使用火绒查杀所选文件", "Huorong Security: scan the selection with Huorong"),
    ("{9F012318-CAA5-402C-9BF6-28EB36F61496}", "火绒安全：粉碎文件", "Huorong Security: shred files"),
    ("{63332668-8CE1-445D-A5EE-25929176714E}", "腾讯电脑管家：扫描病毒", "Tencent PC Manager: scan for viruses"),
    ("{754DF2CE-51E8-4895-B53C-6381418B84AE}", "腾讯电脑管家：文件粉碎", "Tencent PC Manager: shred files"),
    ("{CBDECEF7-7A29-4CBF-A009-2673D82C7BF9}", "腾讯电脑管家：强力卸载", "Tencent PC Manager: force uninstall"),
    ("{C5617F6A-39BB-436D-91CF-61C1B45DD688}", "腾讯电脑管家：深度加速（加速小火箭）", "Tencent PC Manager: deep boost (boost rocket)"),
    ("{B7667919-3765-4815-A66D-98A09BE662D6}", "腾讯电脑管家：清理垃圾", "Tencent PC Manager: clean junk"),
    ("{086F171D-5ED1-4ED2-B736-CFF3AD6A128E}", "360杀毒：使用 360 杀毒扫描", "360 Total Security: scan with 360"),
    ("{7C0F6D57-E799-4C8A-A319-8E2B4D724CF0}", "360安全卫士：扫描/安全菜单", "360 Safeguard: scan/security menu"),
    ("{5E19C0CE-C02C-46C2-98C3-A2E12EDE0E17}", "360：强力卸载与桌面助手", "360: force uninstall and desktop assistant"),
    ("{C4F75DB1-B9F4-425A-9F5B-778911BCF176}", "2345：扫描病毒与强力删除", "2345: scan for viruses and force delete"),
    ("{6B3BA4A8-EC7E-4714-9ECF-EB33995B3384}", "2345 软件管家：卸载软件", "2345 Software Manager: uninstall software"),
    ("{DDEA5705-1BB0-4C03-AC1E-8FF9716A0D51}", "金山毒霸（64 位）：扫描所选项目", "Kingsoft Antivirus (64-bit): scan the selection"),
    ("{D21D88E8-4123-48BA-B0B1-3FDBE4AE5FA4}", "金山毒霸（32 位）：扫描所选项目", "Kingsoft Antivirus (32-bit): scan the selection"),
    ("{367F6AE2-6809-4BED-B09B-228893FB33DD}", "金山毒霸：扫描所选项目", "Kingsoft Antivirus: scan the selection"),
    ("{758C684B-4D10-4BC1-90DA-6BEBF0B4E0B4}", "联想电脑管家：扫描所选项目", "Lenovo PC Manager: scan the selection"),
    ("{C97C3E31-2AF4-4651-9E93-EDE827605A23}", "联想电脑管家：强力卸载此软件", "Lenovo PC Manager: force uninstall this software"),
    ("{C49499AC-DC25-478B-B903-E005012B3DD1}", "智量：使用智量查杀", "ZhiLiang: scan with ZhiLiang"),
    ("{CCA9EFD3-29ED-430A-BA6D-E6BBFF0A60C2}", "McAfee：扫描所选项目", "McAfee: scan the selection"),
    ("{472083B0-C522-11CF-8763-00608CC02F24}", "Avast：扫描所选项目", "Avast: scan the selection"),
    ("{45AC2688-0253-4ED8-97DE-B5370FA7D48A}", "Avira：使用 Avira 扫描所选文件", "Avira: scan the selected file with Avira"),
    ("{9B9F6E01-A5CF-4269-B245-CFF66A7DAEBD}", "卡巴斯基：扫描所选项目", "Kaspersky: scan the selection"),
    ("{57CE581A-0CB6-4266-9CA0-19364C90A0B3}", "Malwarebytes：扫描所选项目", "Malwarebytes: scan the selection"),
    ("{F7CAA2A1-67A2-44BB-B20F-202FD8EB1DAB}", "Norton 360：扫描所选项目", "Norton 360: scan the selection"),
    ("{FAD61B3D-699D-49B2-BE16-7F82CB4C59CA}", "Norton：文件智能分析（File Insight）", "Norton: File Insight analysis"),
    ("{E8215BEA-3290-4C73-964B-75502B9B41B2}", "Norton：文件粉碎（File Shredder）", "Norton: File Shredder"),
    ("{1C7593CB-C1CC-4BA7-BE52-8EEA47F9CB1D}", "瑞星杀毒：扫描所选项目", "Rising Antivirus: scan the selection"),
    ("{0BB81440-5F42-4480-A5F7-770A6F439FC8}", "IObit Malware Fighter：扫描所选项目", "IObit Malware Fighter: scan the selection"),
    ("{B089FE88-FB52-11D3-BDF1-0050DA34150D}", "ESET：使用 ESET 扫描此文件/文件夹", "ESET: scan this file/folder with ESET"),

    // ── 网盘、同步与文件传输 ────────────────────────────────────────────
    ("{53D2405C-48AB-4C8A-8F59-CE0610F13BBC}", "QQ：通过 QQ 发送到好友/群", "QQ: send to a friend or group"),
    ("{6D85624F-305A-491D-8848-C1927AA0D790}", "百度网盘：上传到百度网盘", "Baidu Netdisk: upload to Baidu Netdisk"),
    ("{2008CAF4-A5C1-4037-99A8-699E4D01456D}", "天翼云盘：上传到天翼云盘", "Tianyi Cloud: upload to Tianyi Cloud"),
    ("{1D39A523-4DF5-4562-8FFF-08C740632F4F}", "360云盘：上传/同步到 360 云盘", "360 Cloud: upload/sync to 360 Cloud"),
    ("{EEE949EB-C9ED-4967-98B0-ED4E543BEFA5}", "115网盘：上传到 115 网盘", "115 Cloud: upload to 115 Cloud"),
    ("{171B6B53-17B1-40B7-AFB2-A415B2B40401}", "腾讯微云：上传到腾讯微云", "Tencent Weiyun: upload to Weiyun"),
    ("{5D652B62-B702-496A-92BC-92C308251FEA}", "坚果云：上传/同步到坚果云", "Nutstore: upload/sync to Nutstore"),
    ("{67F4D210-BFC2-4ADD-9A2A-C9B9E1F42C4F}", "WPS 云文档：上传到 WPS 云文档", "WPS Cloud Docs: upload to WPS Cloud Docs"),
    ("{AA147FFB-0B1F-4BB1-9B1E-8D062B35C145}", "WPS 云文档：自动同步文件夹到 WPS 云文档", "WPS Cloud Docs: auto-sync a folder to WPS Cloud Docs"),
    ("{970A26B5-2B84-4B60-8067-1440C229672D}", "钉盘：上传到钉钉钉盘", "DingDrive: upload to DingTalk DingDrive"),
    ("{0229E5E7-09E9-45CF-9228-0228EC7D5F17}", "MEGA：上传/同步到 MEGA 网盘", "MEGA: upload/sync to MEGA"),
    ("{ECD97DE5-3C8F-4ACB-AEEE-CCAB78F7711C}", "Dropbox：移动到 Dropbox、复制链接、共享、Send with Transfer", "Dropbox: Move to Dropbox, Copy link, Share, Send with Transfer"),
    ("{30351349-7B7D-4FCC-81B4-1E394CA267EB}", "TortoiseSVN：SVN 子菜单（检出、更新、提交、日志、差异、还原等）", "TortoiseSVN: SVN submenu (Checkout, Update, Commit, Log, Diff, Revert…)"),
    ("{10A0FDD2-B0C0-4CD4-A7AE-E594CE3B91C8}", "TortoiseGit：Git 子菜单（提交、拉取、推送、日志、分支、合并等）", "TortoiseGit: Git submenu (Commit, Pull, Push, Log, Branch, Merge…)"),
    ("{2A535B11-6CFC-4E85-A75F-0E397B1584CF}", "网易邮箱大师：通过网易邮箱大师发送", "NetEase Mail Master: send via Mail Master"),
    ("{9557F42F-BD61-4E26-9752-33A8A20FC9F9}", "华为电脑管家：分享文件", "Huawei PC Manager: share files"),
    ("{C3DB4192-4C22-428F-8C12-CF9CFABBDD17}", "AirDroid：通过 AirDroid 发送到我的设备", "AirDroid: send to my devices via AirDroid"),
    ("{0B488C12-E68E-44D7-9259-FB8E5DF8BB27}", "内网通：发送到内网通", "Neiwangtong: send via Neiwangtong"),
    ("{256EF94C-697D-4986-B99B-9D3B15D79B49}", "Infinit：通过 Infinit 传输文件", "Infinit: transfer files via Infinit"),
    ("{A97A01B0-3B66-4336-BC9B-168E64BFB296}", "广讯通：发送文件", "Guangxuntong: send files"),
    ("{41B3B91F-D6B3-3430-BB86-A143F85353CA}", "Huawei Share：华为分享", "Huawei Share: share via Huawei Share"),
    ("{1BCA9901-05C3-4D01-8AD4-78DA2EAC9B3F}", "小米互传：发送到小米设备", "Mi Share: send to Xiaomi devices"),

    // ── PDF 与文档工具 ──────────────────────────────────────────────────
    ("{9C5397BB-07BE-4E38-98BA-395F94045091}", "福昕 PDF 编辑器：PDF 编辑/合并/转换菜单", "Foxit PDF Editor: PDF edit/merge/convert menu"),
    ("{27BE7B9D-935F-325C-9A05-63557D69F4F9}", "万兴 PDF 专家：PDF 编辑/转换子菜单", "Wondershare PDFelement: PDF edit/convert submenu"),
    ("{A6595CD1-BF77-430A-A452-18696685F7C7}", "Adobe Acrobat：PDF 转换、合并、编辑子菜单", "Adobe Acrobat: PDF convert, combine and edit submenu"),
    ("{D25B2CAB-8A9A-4517-A9B2-CB5F68A5A802}", "Adobe Acrobat：转换为 Adobe PDF", "Adobe Acrobat: convert to Adobe PDF"),
    ("{1ECDA7BF-4DFA-41D8-9380-1A27B26CFC41}", "WPS PDF：使用 WPS 编辑 PDF", "WPS PDF: edit PDF with WPS"),
    ("{E3ED4700-22D4-41B6-8144-E3F5F1AC5153}", "WPS PDF：使用 WPS 编辑 PDF（另一组件）", "WPS PDF: edit PDF with WPS (another component)"),
    ("{AF1D7D2F-6AE8-4BAA-ABFA-738201F4871C}", "WPS Office：PDF 转换与合并", "WPS Office: PDF convert and merge"),
    ("{B4E15CD0-F916-4C8E-830A-15E3E9D01A1B}", "迅读 PDF 大师：PDF 合并、拆分、转换", "Xundu PDF Master: merge, split and convert PDFs"),
    ("{19A73C67-F0B8-4A28-8C33-9D4EDDD6FCBC}", "云上 PDF：PDF 编辑/转换", "Yunshang PDF: PDF edit/convert"),
    ("{29424E92-60A1-40C0-BF79-1B8472DDE706}", "PDF 猫：使用 PDF 猫编辑器打开", "PDF Cat: open with the PDF Cat editor"),
    ("{29424E91-60A1-40C0-BF79-1B8472DDE606}", "转转大师：使用 PDF 编辑器打开", "Zhuanzhuan Master: open with the PDF editor"),
    ("{098A124A-AA1C-38C8-A65E-D1199A14516A}", "万兴 PDF 专家：转换格式（Convert to...）", "Wondershare PDFelement: Convert to…"),
    ("{FB074836-8286-4089-84DC-F504E9EF621C}", "ABBYY FineReader：OCR 识别与 PDF 转换", "ABBYY FineReader: OCR recognition and PDF conversion"),
    ("{D16ADFE3-66C5-4DF5-9978-87DE0C687E85}", "嗨格式 PDF 转换器：PDF 转换", "Haigeshi PDF Converter: PDF conversion"),
    ("{2ACD35AB-F74A-4C20-AA9B-2DE80081626D}", "PDF-XChange Editor：PDF 编辑/转换子菜单", "PDF-XChange Editor: PDF edit/convert submenu"),
    ("{6C405CEC-8624-4FEF-B3BA-9D4E5A8F58B5}", "迅捷 PDF 转换器：PDF 格式转换", "Xunjie PDF Converter: PDF format conversion"),

    // ── 影音与图像 ──────────────────────────────────────────────────────
    ("{E598560B-28D5-46AA-A14A-8A3BEA34B576}", "幻灯片放映：以幻灯片方式查看图片", "Slide show: view pictures as a slide show"),
    ("{8A734961-C4AA-4741-AC1E-791ACEBF5B39}", "联机购买音乐（旧版 Windows Media 功能）", "Buy music online (legacy Windows Media feature)"),
    ("{F1B9284F-E9DC-4E68-9D7E-42362A59F0FD}", "Windows Media Player：添加到播放列表", "Windows Media Player: Add to playlist"),
    ("{CE3FB1D1-02AE-4A5F-A6E9-D9F1B4073E6C}", "Windows Media Player：使用它播放", "Windows Media Player: Play with Windows Media Player"),
    ("{7D4734E6-047E-41E2-AEAA-E763B4739DC4}", "Media Player：使用新版播放器播放", "Media Player: Play with the new Media Player"),
    ("{9B6D38F3-8EF4-48A5-AD30-FFFFFFFFFFFF}", "Honeyview：用 Honeyview 查看图片", "Honeyview: view the image with Honeyview"),
    ("{C2396F1E-4BA2-4B7D-857A-F764761C012B}", "ACDSee：看图/编辑图片", "ACDSee: view/edit images"),
    ("{83A97A48-F5D7-4D12-8BA3-5263A016D936}", "光影魔术手 4.0：编辑图片", "nEO iMAGING 4.0: edit the image"),
    ("{8F556DA3-987D-47B0-AA88-EB8D52FE1B9A}", "迅雷影音：播放组件菜单", "Xunlei Player: playback component menu"),
    ("{5CD76C57-6893-478A-B776-47E7C82504BE}", "爱奇艺万能联播：播放所选媒体", "iQIYI Universal Player: play the selected media"),
    ("{A3888921-CFD3-4A6B-89BF-08E6B95716E8}", "图片工厂：图片编辑/批量处理", "Picture Factory: image editing/batch processing"),
    ("{51B4D7E5-7568-4234-B4BB-47FB3C016A69}", "PowerToys：调整图片大小（Image Resizer）", "PowerToys: Resize pictures (Image Resizer)"),
    ("{5C6A637C-9780-4D0F-A379-4732EDCCE7C3}", "网易云音乐：播放所选音乐", "NetEase Cloud Music: play the selected music"),
    ("{1F77B17B-F531-44DB-ACA4-76ABB5010A28}", "AIMP：用 AIMP 播放音乐", "AIMP: play music with AIMP"),
    ("{8E7861BB-3A13-40A1-AF25-633458757201}", "QQ影音：播放所选媒体", "QQ Player: play the selected media"),
    ("{7A1884A3-F647-49BE-B93C-8FFAF4A1F1BF}", "PP 视频：使用 PP 视频播放", "PPStream: play with PPStream"),
    ("{8F556DA3-987D-47B0-AA88-EB8D52FE1B99}", "迅雷影音：播放所选媒体", "Xunlei Player: play the selected media"),
    ("{4D2FBA8D-621B-4447-AF6D-5794F479C4A5}", "爱奇艺看图：查看图片", "iQIYI Image Viewer: view the image"),
    ("{4A34B3E3-F50E-4FF6-8979-7E4176466FF2}", "SageThumbs：快速预览缩略图", "SageThumbs: quick thumbnail preview"),
    ("{D149B06B-BC31-4425-B5BB-0E04308982AE}", "百图秀：用百图秀打开图片", "Baituxiu: open the image with Baituxiu"),
    ("{5ADD1A3C-29E2-4D18-B79A-C56E1DF5486C}", "百图秀：图片处理子菜单", "Baituxiu: image processing submenu"),
    ("{1BB8F8E1-6492-4EC9-AC40-9AD0F5C01FA2}", "鲨鱼看图：查看图片", "Shayu Viewer: view the image"),
    ("{A2CF4243-6525-4764-B3F5-2FCDE2F47989}", "MPC-BE：用播放器打开媒体", "MPC-BE: open media in MPC-BE"),

    // ── 桌面美化与开始菜单工具 ──────────────────────────────────────────
    ("{CF444751-60FC-48B8-AC0F-363063EB2A9E}", "腾讯电脑管家：开启桌面整理", "Tencent PC Manager: enable desktop organizer"),
    ("{B3A2F1A4-10A2-410C-9C19-622B621C61D0}", "小鸟壁纸：更换桌面壁纸", "Xiaoniao Wallpaper: change the desktop wallpaper"),
    ("{3B7162FB-4389-40C8-83A5-DA10D491EC66}", "小智桌面：映射此文件夹到桌面", "Xiaozhi Desktop: map this folder to the desktop"),
    ("{96BABF4F-7C38-4885-B407-3800F461669B}", "火萤视频桌面：设为动态壁纸", "Huoying Video Desktop: set as live wallpaper"),
    ("{C3C76829-1D8B-49A2-AFB4-196C443F1B0B}", "人工桌面：设为桌面", "Rengong Desktop: set as desktop"),
    ("{A2A9545D-A0C2-42B4-9708-A0B2BADD77C9}", "StartIsBack：附到“开始”菜单", "StartIsBack: Pin to Start menu"),
    ("{6A451C0A-9597-4915-BCCE-6E859BC996B2}", "Start10：固定到开始屏幕", "Start10: Pin to Start"),
    ("{AF8FA9C9-9907-463E-BDC3-4CC1200D6310}", "Start Menu 8：开始菜单工具", "Start Menu 8: Start menu tool"),
    ("{07451604-FBE4-4475-9DD6-261B7B619417}", "腾讯电脑管家：经典开始菜单", "Tencent PC Manager: classic Start menu"),
    ("{2D5AD9EB-31BC-48F7-A438-28F363632C73}", "布丁桌面：开启桌面整理", "Pudding Desktop: enable desktop organizer"),
    ("{B5E436BC-642A-4BF6-B725-26038AF26E89}", "元气/猎豹轻桌面：开启桌面整理", "Yuanqi / Cheetah Desktop: enable desktop organizer"),
    ("{5F8D079B-8CE6-4F58-BF10-55C1B68D88F3}", "选择颜色设置（色彩配置相关）", "Choose color settings (color profile related)"),
    ("{6C125022-639D-43CC-9F3D-647E6CC69EF1}", "ContextBG：自定义右键菜单背景", "ContextBG: customize the context menu background"),

    // ── 文本编辑与文件处理工具 ──────────────────────────────────────────
    ("{B298D29A-A6ED-11DE-BA8C-A68E55D89593}", "Notepad++（64 位）：使用 Notepad++ 编辑", "Notepad++ (64-bit): Edit with Notepad++"),
    ("{00F3C2EC-A6EE-11DE-A03A-EF8F55D89593}", "Notepad++（旧版）：使用 Notepad++ 编辑", "Notepad++ (legacy): Edit with Notepad++"),
    ("{36D94110-787C-4828-9C1B-0DAFEBC36069}", "EditPlus：使用 EditPlus 编辑文本", "EditPlus: edit text with EditPlus"),
    ("{B5EEDEE0-C06E-11CF-8C56-444553540000}", "UltraEdit：使用 UltraEdit 编辑文本", "UltraEdit: edit text with UltraEdit"),
    ("{51EEE242-AD87-11D3-9C1E-0090278BBD99}", "Vim：使用 Vim 编辑文本", "Vim: edit text with Vim"),
    ("{ED90173A-3B4C-4E7E-B9CF-79714425D4B5}", "PSPad：使用 PSPad 编辑器编辑文本", "PSPad: edit text with the PSPad editor"),
    ("{A3777921-CFD3-4A6B-89BF-08E6B95716E8}", "格式工厂：音视频/图片格式转换子菜单", "Format Factory: audio/video/image format conversion submenu"),
    ("{AF9B72B5-F4E4-44B0-A3D9-B55B748EFE90}", "File Converter：转换为其他文件格式", "File Converter: convert to another file format"),
    ("{DDE4BEEB-DDE6-48FD-8EB5-035C09923F83}", "Unlocker：解除被占用的文件并删除/移动", "Unlocker: unlock a locked file and delete/move it"),
    ("{0BB27CDA-7029-4C0E-9C56-D922B229F0EB}", "LockHunter：解除文件锁定", "LockHunter: unlock files"),
    ("{410BF280-86EF-4E0F-8279-EC5848546AD3}", "IObit Unlocker：解除文件占用", "IObit Unlocker: unlock files in use"),
    ("{836AB26C-2DE4-41D3-AC24-4C6C2699B960}", "IObit Uninstaller：强力卸载", "IObit Uninstaller: force uninstall"),
    ("{2803063F-4B8D-4DC6-8874-D1802487FE2D}", "Advanced SystemCare：系统优化/清理", "Advanced SystemCare: system optimization/cleanup"),
    ("{FE8E6AD6-DABE-45E1-88C2-48DC4578924C}", "Uninstall Tool：卸载程序", "Uninstall Tool: uninstall a program"),
    ("{2C5515DC-2A7E-4BFD-B813-CACC2B685EB7}", "Revo Uninstaller Pro：卸载并清理残留", "Revo Uninstaller Pro: uninstall and clean leftovers"),
    ("{B3026062-4D7E-3601-9A6B-622CEAC3FC5C}", "File Governor：文件管理工具", "File Governor: file management tool"),
    ("{1650DC30-2343-498A-B49A-37B90918F611}", "CleanMyPC：系统清理", "CleanMyPC: system cleanup"),
    ("{6CB83A5A-AA68-4895-9F54-175E789AE149}", "Balabolka：朗读所选文本", "Balabolka: read the selected text aloud"),
    ("{0440049F-D1DC-4E46-B27B-98393D79486B}", "PowerToys：批量重命名（PowerRename）", "PowerToys: Rename with PowerRename"),
    ("{2E7A2C6C-B938-40A4-BA1C-C7EC982DC202}", "Autodesk：发布 DWF", "Autodesk: Publish DWF"),
    ("{57FA2D12-D22D-490A-805A-5CB48E84F12A}", "Beyond Compare：与所选文件/文件夹比较", "Beyond Compare: compare with the selected file/folder"),
    ("{C3B42C03-C1B7-4C1A-B384-BBAE19646333}", "UltraCompare：文件/文件夹比较", "UltraCompare: compare files/folders"),
    ("{1ED0F018-76B9-4DB9-9C06-CA0F3088F04F}", "FileLocator Pro：在文件中搜索内容", "FileLocator Pro: search inside files"),
    ("{C1B2C38F-3DCA-4E3D-BC34-D5B87B636543}", "FileMenu Tools：资源管理器增强工具子菜单", "FileMenu Tools: Explorer tools submenu"),
    ("{189F1E63-33A7-404B-B2F6-8C76A452CC54}", "Smart Defrag：磁盘碎片整理", "Smart Defrag: defragment disks"),
    ("{4380C993-0C43-4E02-9A7A-0D40B6EA7590}", "Defraggler：磁盘碎片整理", "Defraggler: defragment disks"),
    ("{271DC252-6FE1-4D59-9053-E4CF50AB99DE}", "VMware：用虚拟机打开/运行", "VMware: open/run in a virtual machine"),
    ("{E4D28EDC-8C0B-43EE-9E7D-C8A8682334DC}", "VMware（64 位）：用虚拟机打开/运行", "VMware (64-bit): open/run in a virtual machine"),
    ("{C52B9871-E5E9-41FD-B84D-C5ACADBEC7AE}", "Locale Emulator：以指定区域设置运行程序", "Locale Emulator: run the program with a chosen locale"),
    ("{0A479751-02BC-11D3-A855-0004AC2568AA}", "NTFS 文件链接扩展配置工具", "NTFS file link extension configuration tool"),
    ("{FDF253AC-1724-4853-BE34-C2DBC18FB5CA}", "Copywhiz：复制/备份所选文件", "Copywhiz: copy/back up the selected files"),
    ("{6C467336-8281-4E60-8204-430CED96822D}", "共享文件夹同步：同步所选项目", "Shared Folder Sync: sync the selection"),
    ("{6FA85DAD-AC32-4D74-9CBA-6A1C038F9A56}", "文档加密/解密工具", "Document encrypt/decrypt tool"),
    ("{EF479680-EA35-4EA9-B093-7114F3E3E0DA}", "Directory Lister：生成文件夹列表", "Directory Lister: generate a folder listing"),
    ("{8E57C449-7891-49BB-80E5-DDAC375F8AC8}", "WPS 微表格：使用微表格打开", "WPS Spreadsheets Lite: open with Spreadsheets Lite"),
    ("{0D8B46EA-7D35-4921-B88C-7E2B1E2D80F0}", "WPS Office：用 WPS 打开/编辑", "WPS Office: open/edit with WPS"),
    ("{53506455-E799-443F-ADDB-891CA6EFC928}", "快吧游戏：扫描游戏", "Kuaiba Games: scan for games"),
    ("{2A118EB5-5797-4F5E-8B3D-F4ECBA3C98E4}", "Adobe Creative Cloud：Core Sync 同步与共享", "Adobe Creative Cloud: Core Sync sync and share"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_canonical_unique_and_described() {
        let mut seen = std::collections::HashSet::new();
        for (id, zh, en) in KNOWN {
            assert_eq!(crate::menu::canonical_clsid(id).as_deref(), Some(*id), "CLSID 需为带花括号的大写标准写法: {id}");
            assert!(seen.insert(*id), "CLSID 重复: {id}");
            assert!(!zh.trim().is_empty(), "缺少中文功能说明: {id}");
            assert!(!en.trim().is_empty(), "missing English description: {id}");
        }
        let (id, zh, en) = KNOWN[0];
        assert_eq!(describe(&id.to_lowercase()), Some(en), "tests run in the Russian language, which falls back to English");
        assert_ne!(zh, en);
        assert_eq!(describe("{11111111-2222-3333-4444-555555555555}"), None);
    }
}
