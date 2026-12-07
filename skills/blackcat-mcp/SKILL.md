---
name: blackcat-mcp
description: 使用 243 上的黑猫 MCP 查询或申请 MySQL 权限、查看表结构、按主键改值或查询本账号的 SVN 操作审计。
---

使用 Codex 中名为 `blackcat` 的服务端 MCP。已有个人令牌可直接使用。首次接入且只需查表或改值时，可以自助注册。

## MCP 自助注册

用户说「注册黑猫 MCP」时，在用户自己的电脑、项目根目录调用本 skill 的 `scripts/register-self.cjs`。Windows PowerShell 和 Linux Bash 使用同一条命令。

```sh
node skills/blackcat-mcp/scripts/register-self.cjs --name "本人显示名"
```

任何内网使用者都可以自助注册。脚本通过 `/mcp/register` 的 `register_self` 创建唯一的 `self-…` 账号，把令牌保存在本项目的 `.codex/blackcat-mcp-headers.json`，并调用 `get_identity` 核对回执。重试复用同一份本地凭据。按下文加载令牌并启动 Codex。

自助账号可以直接申请公共范围内的读写权限，申请记录和改值审计记在自己的 `self-…` 账号下，`svnUsername` 为 `null`。如需沿用已核验的业务账号和 SVN 署名，使用对应客户端配置的 `selfAccountId` 绑定。有效期为 90 天，运行 `node skills/blackcat-mcp/scripts/register-self.cjs --renew` 可从当天续期 90 天。

## 绑定已有黑猫和 SVN 身份

先请使用者在本人已登录的黑猫桌面端会话中调用中心服务 `GET /me`，只回报 `username`。这个值才是令牌绑定的黑猫账号，`displayName` 仅用于展示。再独立核对本人实际使用的 SVN 用户名，记录为 `svnUsername`。两个名字可以不同。仅在确认本人没有黑猫账号时注册；MCP 返回 `401` 只说明本次鉴权失败。

若已按 SVN 名误建同名黑猫账号，先核对原账号、重复账号和现有令牌绑定。由管理员核实归属后，为正确的一对身份签发新令牌并交给本人；旧令牌单独处理，避免持有人沿用旧令牌访问另一身份。验收时用 `get_identity` 将 `username`、`svnUsername` 分别与核对值逐项比对。

## 加载令牌

从脚本生成的 `.codex/blackcat-mcp-headers.json` 加载令牌，再在同一终端启动 Codex。已有可以用的个人令牌时也可在同一路径保存 `{"Authorization":"Bearer <个人令牌>"}`。若项目还没有配置 `blackcat`，在启动 Codex 前执行一次：

```sh
codex mcp add blackcat --url http://192.168.1.243:8767/mcp --bearer-token-env-var BLACKCAT_MCP_TOKEN
```

Linux（Bash）：

```bash
BLACKCAT_MCP_TOKEN=$(node -p "require('./.codex/blackcat-mcp-headers.json').Authorization.slice(7)") &&
  export BLACKCAT_MCP_TOKEN && codex
```

Windows（PowerShell）：

```powershell
& {
    $file = '.codex/blackcat-mcp-headers.json'
    $headers = Get-Content -Raw -Encoding UTF8 -LiteralPath $file -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop
    if ($headers.Authorization -cnotmatch '\ABearer ([0-9a-fA-F]{64})\z') {
        throw '请先运行上方自助注册命令，或配置已有的个人令牌。'
    }
    $env:BLACKCAT_MCP_TOKEN = $headers.Authorization.Substring(7)
    codex -C (Get-Location).ProviderPath
}
```

## 数据操作

- 用 `get_identity` 核对黑猫账号和 SVN 用户名，用 `list_connections` 获取已授权的连接，写入前确认 `canWrite` 为 `true`。
- 「查看所有数据库」使用 `list_connections` 的 `availableDatabases` 查看实例实时业务库目录和各库的 `canRequestRead`、`canRequestWrite`。从 `connections` 核对当前能用的连接和 `canWrite`。按库名申请后重新获取连接 ID，再用 `list_tables` 查看表清单。
- 「申请查看所有数据库」：调用 `request_database_access`，传入 `{"scope":"all_databases","permission":"read","reason":"核对 243:8306 全部数据库"}`。只申请全部配置库时用 `all_cfg_actcfg`，单库填写库名。改单元格和改表结构分别用 `write` 和 `schema`。
- `read` 和 `write` 自助申请即时生效。报告回执中的 `requestId`、`status` 和实际覆盖的 `databases`。旧读写申请仍显示 `pending` 时，按原范围和权限重提以沿用编号。用 `list_access_requests` 查记录，用 `list_connections`、`list_tables` 核对实际访问范围。结构变更单独走 `schema` 申请。
- 用户已指定目标并授权修复时，先检查 `canWrite`。缺少写权限就以确切库名为 `scope` 调用 `request_database_access`，`permission` 填 `write`，理由写明本次修复。收到 `approved` 后重新取连接 ID，沿用原授权继续核对和修改。
- 目标区服写申请被拒时，读取该库的 `writeBlockedBy`。`mysqlSelect` 或 `mysqlUpdate` 表示业务连接缺少黑猫可识别的对应库级权限。`clientPolicy` 表示目标实例不在生效的自助写范围。已获授权维护接入时，检查服务端公共 `selfService`、实际使用的 `instanceDataUrl` 和 MySQL 授权，补齐后重试原申请。
- 243 上的 MySQL 验收只使用已运行的 `192.168.1.243:8306` 实例，测试写入限定在已授权的测试表。
- 用 `list_tables` 和 `describe_table` 核对表与主键。用 `read_table_page` 读取数据并按 `nextOffset` 翻页。字段值以字符串或 `null` 返回。
- 改值前读回目标、完整主键和旧值，确认用户已授权这项修改。用 `update_cell` 传入 `connectionId`、`table`、`primaryKey`、`column`、`expectedValue`、`newValue`、`confirmed: true` 和本次操作的 UUID `requestId`。
- 用 `list_operation_records` 核对写入记录，报告操作账号、SVN 用户名、旧值、新值和状态。遇到 `mcp_pending` 或提交结果不明时，先读当前值并核对原审计 ID，再决定后续操作。

## 调用报错时

1. 从最后成功的一步定位。用 `codex mcp list` 核对配置。端点超时先查网络。HTTP 401 时核对启动终端的 `BLACKCAT_MCP_TOKEN`。没有令牌且仅需查表或改值时，先自助注册。自助令牌检查是否到期，业务绑定令牌检查绑定是否有效。以 `get_identity` 核对身份，诊断中只显示检查结果。
2. 身份正确但目标库表不可用时，核对回执中的 `databases` 和目标连接的表白名单。读写申请返回范围为空的错误时，检查目标库是否已接入、服务账号的 MySQL 权限，以及该客户端的自助读写范围。
3. 在当前任务授权范围内自行修复已定位的问题，并回到失败的那一步验证。查询可直接重试。申请或写入结果不明时，先核对已有申请、审计和实际数据，再决定是否重试。
4. 仍受阻时，告诉用户最后成功的步骤、失败的命令或工具、脱敏后的错误、已做的检查和继续所需的操作。修复经原流程验证后，可把有复用价值的修正补进本 skill，注明适用的平台或条件。
