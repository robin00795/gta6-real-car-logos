# GTA VI 真实车标与简体中文真车名（2.2.0 汉化分支）

本分支在原版 `gta6-real-car-logos 2.2.0` 基础上同步全部上游改进，并提供完整的简体中文（`zh-CN`）真实品牌与车型名称汉化：

- 覆盖 `data/lang/chinesesimp_final.rpf` 中全部 700 处修改（`idb_vehicle` 191 条 + `global` 509 条），对应全部 179 款真实车辆及上车品牌名（v2.2 新增庞巴迪不法之徒、弗利特伍德 Pace Arrow 房车、约翰迪尔 7810、奥什科什 HEMTT、彼得比尔特 537/359，改名福特全顺、'98 丰田 Aristo、英菲尼迪 Q45，补全大众/劳斯莱斯/悍马/AMC/弗利特伍德/奥什科什/约翰迪尔/彼得比尔特等上车品牌名，并同步更新 `idb_vehicle` 对应词条）。
- 保留原版简中补丁中的 3 处异常词条修正：
  - `比尔医生的瞬息`：`Dr. Bill's LaCrosse` -> `比尔医生的君越`
  - `冒险家警用猛牛`：`冒险家警用Charger` -> `道奇警用战马`
  - `救护车`：`Ambulance` -> `救护车`
- 完整集成上游 v2.2 特性：
  - 新版 `carswap.dll` 支持 LMB 0.9、Hustler、Tequila 等原生 DirectStorage 启动器，补丁槽位扩展至 256，可与 Welcome to Miami 自由顺序共存安装/卸载。
  - 安装器新增松散容错模式：若游戏版本或部分文件与 Xbox 1.0.2.1 不一致，列出差异后可选择继续仅安装匹配项，不修改任何游戏本体文件。
  - 自动识别启动器根目录内的 `mods` 文件夹，并通过文件锁检测未知启动器运行状态。
  - 新增 `Install.bat` / `Uninstall.bat`（优先调用 `logos-installer.exe`，自动回退兼容本地编译的 `logos-installeur.exe`）。
- 安装器默认生成汉化版 `noms_chinesesimp.carpatch`，并同步写入 `mods\carswap\logos-sauvegarde\liste.json` 校验值以支持 `Uninstall.bat` 完整卸载；如需保留原版英文车名，可附加 `--en-names`。

## 命令行用法

```powershell
# 完整安装（默认启用简体中文真车名汉化；兼容 --jeu / --oui 旧参数）
.\logos-installer.exe --game "<游戏目录>" --mods "<启动器或mods目录>" --pak "<logos.pak路径>" --dll "<carswap.dll路径>" --yes

# 使用原版英文车名安装
.\logos-installer.exe --game "<游戏目录>" --mods "<启动器或mods目录>" --en-names --yes

# 仅重编并更新已安装目录中的简体中文车名补丁
.\logos-installer.exe --patch-zh "<游戏目录>" "<启动器或mods目录>"

# 卸载（兼容 --retour 旧参数）
.\logos-installer.exe --undo --mods "<启动器或mods目录>"
```

## 重要提示（dstorage 缓存）

安装或更新补丁后，如启动器启用了持久化 DirectStorage 缓存（Vodka、VIctory Suspect、LMB、BEER 等），请先关闭游戏与启动器并清空缓存目录下的 `dstorage` 文件夹，否则旧缓存会在内存替换生效前命中，导致远景残留旧车标或部分车体部件消失。
