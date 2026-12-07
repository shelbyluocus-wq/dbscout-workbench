/**
 * @file 黑猫 MCP 自助注册和续期；从项目根目录运行
 */
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const endpoint = 'http://192.168.1.243:8767/mcp';
const headerFile = path.resolve('.codex', 'blackcat-mcp-headers.json');
const provenance = 'blackcat-self-v1';

async function call(url, name, args, token) {
    const headers = { 'Content-Type': 'application/json' };
    if (token) headers.Authorization = 'Bearer ' + token;
    const res = await fetch(url, {
        method: 'POST', headers, redirect: 'error', signal: AbortSignal.timeout(8000),
        body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } }),
    });
    if (!res.ok) throw new Error('黑猫 HTTP ' + res.status);
    const msg = (await res.json()).result;
    if (!msg || msg.isError) throw new Error(msg?.content?.[0]?.text || 'MCP 回执无效');
    return JSON.parse(msg.content[0].text);
}

function readHeader() {
    try { return JSON.parse(fs.readFileSync(headerFile, 'utf8').replace(/^\uFEFF/, '')); }
    catch (e) {
        if (e.code === 'ENOENT') return null;
        throw new Error('个人令牌文件无法读取，请检查 JSON 格式。');
    }
}

async function main() {
    const [mode, value] = process.argv.slice(2);
    if (!(mode === '--renew' || (mode === '--name' && value?.trim()))) {
        throw new Error('用法：register-self.cjs --name "显示名" 或 --renew');
    }
    if (mode === '--name' && ([...value.trim()].length > 64 || /[\u0000-\u001f\u007f-\u009f]/.test(value))) throw new Error('显示名需为 1 至 64 个可见字符');
    fs.mkdirSync(path.dirname(headerFile), {recursive:true,mode:0o700});
    let header = readHeader();
    if (mode === '--renew') {
        if (header?.registration !== provenance) throw new Error('请先注册本机自助账号。');
        return call(endpoint, 'renew_self', {}, localToken(header));
    }
    if (header && header.registration !== provenance && header.Authorization !== 'Bearer <个人令牌>') {
        throw new Error('已有个人令牌文件。请通过 get_identity 核对现有身份。');
    }
    if (header?.registration !== provenance) {
        const candidate = { Authorization:'Bearer '+crypto.randomBytes(32).toString('hex'), registration:provenance };
        const handle = fs.openSync(headerFile, header ? 'r+' : 'wx', 0o600);
        try {
            if (header) {
                const current = JSON.parse(fs.readFileSync(handle,'utf8').replace(/^\uFEFF/, ''));
                if (current.Authorization !== 'Bearer <个人令牌>') throw new Error('令牌文件已改变，请重新运行。');
            }
            const bytes=Buffer.from(JSON.stringify(candidate)+'\n');
            if (process.platform !== 'win32') fs.fchmodSync(handle,0o600);
            fs.writeSync(handle,bytes,0,bytes.length,0);
            fs.ftruncateSync(handle,bytes.length);
            fs.fsyncSync(handle);
        } finally { fs.closeSync(handle); }
        header = candidate;
    }
    const token = localToken(header);
    const tokenHash = crypto.createHash('sha256').update(token).digest('hex');
    const created = await call(endpoint+'/register','register_self',{displayName:value.trim(),tokenHash});
    const actual = await call(endpoint,'get_identity',{},token);
    if ((actual.selfAccountId || actual.username) !== created.username) throw new Error('注册身份核对失败。');
    return actual;
}
function localToken(header) {
    const m = /^Bearer ([0-9a-f]{64})$/.exec(header.Authorization);
    if (!m) throw new Error('自助令牌文件格式错误。');
    return m[1];
}
main().then(r=>console.log(JSON.stringify({username:r.username,displayName:r.displayName,svnUsername:r.svnUsername,expiresAt:r.expiresAt})))
    .catch(e=>{console.error(e instanceof SyntaxError ? '令牌文件或服务回执格式错误' : e.message);process.exitCode=1;});
