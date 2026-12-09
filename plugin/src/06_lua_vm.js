// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        // ================= Embedded RisuAI Lua Trigger Subset VM =================
        class LuaReturnSignal {
            constructor(vals) { this.vals = vals; }
        }
        class LuaBreakSignal {}
        class LuaMultiRet {
            constructor(vals) { this.vals = vals; }
        }
        class LuaPromptPause {
            constructor(info) { this.info = info; }
        }
        class LuaTable {
            constructor() { this.map = new Map(); }
            get(k) { return this.map.has(k) ? this.map.get(k) : null; }
            set(k, v) {
                if (v === null || v === undefined) this.map.delete(k);
                else this.map.set(k, v);
            }
            length() {
                let n = 0;
                while (this.map.has(n + 1)) n++;
                return n;
            }
        }

        function luaIsTruthy(v) {
            return v !== null && v !== undefined && v !== false;
        }
        function luaFirstVal(v) {
            return v instanceof LuaMultiRet ? (v.vals.length ? v.vals[0] : null) : (v === undefined ? null : v);
        }
        function luaExpandVals(rawVals) {
            const out = [];
            for (let i = 0; i < rawVals.length; i++) {
                const v = rawVals[i];
                if (v instanceof LuaMultiRet) {
                    if (i === rawVals.length - 1) out.push(...v.vals);
                    else out.push(v.vals.length ? v.vals[0] : null);
                } else {
                    out.push(v === undefined ? null : v);
                }
            }
            return out;
        }
        function luaToNum(v) {
            if (typeof v === 'number') return v;
            if (typeof v === 'string') {
                const t = v.trim();
                if (!t) return NaN;
                const n = Number(t);
                return Number.isFinite(n) ? n : NaN;
            }
            return NaN;
        }
        function luaToStr(v) {
            if (v === null || v === undefined) return 'nil';
            if (typeof v === 'boolean') return v ? 'true' : 'false';
            if (typeof v === 'number') return String(v);
            if (typeof v === 'string') return v;
            if (v instanceof LuaTable) return 'table';
            if (typeof v === 'function') return 'function';
            return String(v);
        }
        function toLuaValue(jsVal) {
            if (jsVal === null || jsVal === undefined) return null;
            if (Array.isArray(jsVal)) {
                const t = new LuaTable();
                for (let i = 0; i < jsVal.length; i++) t.set(i + 1, toLuaValue(jsVal[i]));
                return t;
            }
            if (typeof jsVal === 'object' && !(jsVal instanceof LuaTable)) {
                const t = new LuaTable();
                for (const [k, v] of Object.entries(jsVal)) t.set(k, toLuaValue(v));
                return t;
            }
            return jsVal;
        }
        function luaTableToArray(tbl) {
            if (Array.isArray(tbl)) return tbl.map((x) => luaToStr(x));
            if (!(tbl instanceof LuaTable)) return [];
            const out = [];
            const len = tbl.length();
            for (let i = 1; i <= len; i++) out.push(luaToStr(tbl.get(i)));
            return out;
        }

        function luaPatternClassChar(ch) {
            switch (ch) {
                case 'a': return 'A-Za-z';
                case 'A': return '^A-Za-z';
                case 'd': return '0-9';
                case 'D': return '^0-9';
                case 'l': return 'a-z';
                case 'L': return '^a-z';
                case 'u': return 'A-Z';
                case 'U': return '^A-Z';
                case 'w': return 'A-Za-z0-9';
                case 'W': return '^A-Za-z0-9';
                case 's': return '\\s';
                case 'S': return '\\S';
                case 'x': return '0-9A-Fa-f';
                case 'X': return '^0-9A-Fa-f';
                case 'c': return '\\x00-\\x1f\\x7f';
                case 'C': return '^\\x00-\\x1f\\x7f';
                case 'p': return '\\x21-\\x2f\\x3a-\\x40\\x5b-\\x60\\x7b-\\x7e';
                case 'P': return '^\\x21-\\x2f\\x3a-\\x40\\x5b-\\x60\\x7b-\\x7e';
                case 'z': return '\\x00';
                default: return null;
            }
        }
        function luaEscapeRegex(ch) {
            return ch.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
        }
        function luaPatternToRegExp(pat, global = false) {
            const s = String(pat || '');
            let rs = '';
            let i = 0;
            while (i < s.length) {
                const c = s[i];
                if (c === '^' && i === 0) {
                    rs += '^';
                    i++;
                    continue;
                }
                if (c === '$' && i === s.length - 1) {
                    rs += '$';
                    i++;
                    continue;
                }
                let atom = '';
                if (c === '%' && i + 1 < s.length) {
                    const nxt = s[i + 1];
                    const cls = luaPatternClassChar(nxt);
                    atom = cls ? `[${cls}]` : luaEscapeRegex(nxt);
                    i += 2;
                } else if (c === '[') {
                    let j = i + 1;
                    let cls = '[';
                    if (s[j] === '^') { cls += '^'; j++; }
                    if (s[j] === ']') { cls += '\\]'; j++; }
                    while (j < s.length && s[j] !== ']') {
                        if (s[j] === '%' && j + 1 < s.length) {
                            const pCls = luaPatternClassChar(s[j + 1]);
                            cls += pCls ? pCls : luaEscapeRegex(s[j + 1]);
                            j += 2;
                        } else if (s[j] === '\\' || s[j] === '[') {
                            cls += '\\' + s[j++];
                        } else {
                            cls += s[j++];
                        }
                    }
                    cls += ']';
                    atom = cls;
                    i = j < s.length ? j + 1 : s.length;
                } else if (c === '.') {
                    atom = '[\\s\\S]';
                    i++;
                } else if (c === '(' || c === ')') {
                    rs += c;
                    i++;
                    continue;
                } else {
                    atom = luaEscapeRegex(c);
                    i++;
                }

                const q = s[i];
                if (q === '-') {
                    rs += atom + '*?';
                    i++;
                } else if (q === '*' || q === '+' || q === '?') {
                    rs += atom + q;
                    i++;
                } else {
                    rs += atom;
                }
            }
            return new RegExp(rs, global ? 'g' : '');
        }
        function luaStringFormat(fmt, args) {
            let idx = 0;
            return String(fmt || '').replace(/%(%|[-+0 #]*\d*(?:\.\d+)?[diuoxXeEfFgGsScq])/g, (m, spec) => {
                if (spec === '%') return '%';
                const val = args[idx++];
                const type = spec[spec.length - 1];
                const flagsMatch = spec.slice(0, -1).match(/^([-+0 #]*)(\d*)(?:\.(\d+))?$/);
                const flags = (flagsMatch && flagsMatch[1]) || '';
                const width = (flagsMatch && flagsMatch[2]) ? parseInt(flagsMatch[2], 10) : 0;
                const prec = (flagsMatch && flagsMatch[3] !== undefined) ? parseInt(flagsMatch[3], 10) : null;
                let out = '';
                if (type === 'd' || type === 'i' || type === 'u') {
                    const n = Math.trunc(Number(val) || 0);
                    const neg = n < 0;
                    let digits = String(Math.abs(n));
                    const padLen = prec !== null ? prec : (flags.includes('0') ? Math.max(0, width - (neg ? 1 : 0)) : 0);
                    if (digits.length < padLen) digits = digits.padStart(padLen, '0');
                    out = (neg ? '-' : '') + digits;
                } else if (type === 'x' || type === 'X') {
                    const n = Math.trunc(Number(val) || 0) >>> 0;
                    out = n.toString(16);
                    if (type === 'X') out = out.toUpperCase();
                } else if (type === 'o') {
                    out = (Math.trunc(Number(val) || 0) >>> 0).toString(8);
                } else if (type === 'f' || type === 'F' || type === 'g' || type === 'G') {
                    const n = Number(val) || 0;
                    out = prec !== null ? n.toFixed(prec) : String(n);
                } else if (type === 'c') {
                    out = String.fromCharCode(Number(val) || 0);
                } else if (type === 'q') {
                    out = JSON.stringify(luaToStr(val));
                } else {
                    out = luaToStr(val);
                    if (prec !== null) out = out.slice(0, prec);
                }
                if (width && out.length < width) {
                    const padChar = (flags.includes('0') && 'diuoxXfFgG'.includes(type) && !flags.includes('-')) ? '0' : ' ';
                    out = flags.includes('-') ? out.padEnd(width, ' ') : out.padStart(width, padChar);
                }
                return out;
            });
        }

        function tokenizeLua(src) {
            const keywords = new Set([
                'and', 'break', 'do', 'else', 'elseif', 'end', 'false', 'for', 'function',
                'goto', 'if', 'in', 'local', 'nil', 'not', 'or', 'repeat', 'return',
                'then', 'true', 'until', 'while',
            ]);
            const tokens = [];
            let i = 0;
            const len = src.length;

            const readLongBracket = (startIdx) => {
                if (src[startIdx] !== '[') return null;
                let j = startIdx + 1;
                while (j < len && src[j] === '=') j++;
                if (src[j] !== '[') return null;
                const eqCount = j - startIdx - 1;
                const closeSeq = ']' + '='.repeat(eqCount) + ']';
                let bodyStart = j + 1;
                if (src[bodyStart] === '\r' && src[bodyStart + 1] === '\n') bodyStart += 2;
                else if (src[bodyStart] === '\n') bodyStart += 1;
                const closeIdx = src.indexOf(closeSeq, bodyStart);
                if (closeIdx < 0) throw new Error('Unclosed long bracket in Lua');
                return { text: src.slice(bodyStart, closeIdx), end: closeIdx + closeSeq.length };
            };

            while (i < len) {
                const c = src[i];
                if (c === ' ' || c === '\t' || c === '\r' || c === '\n' || c === '\u00A0') {
                    i++;
                    continue;
                }
                if (c === '-' && src[i + 1] === '-') {
                    if (src[i + 2] === '[') {
                        const lb = readLongBracket(i + 2);
                        if (lb) { i = lb.end; continue; }
                    }
                    while (i < len && src[i] !== '\n') i++;
                    continue;
                }
                if (c === '[') {
                    const lb = readLongBracket(i);
                    if (lb) {
                        tokens.push({ t: 'str', v: lb.text });
                        i = lb.end;
                        continue;
                    }
                }
                if (c === '"' || c === "'") {
                    const q = c;
                    i++;
                    let out = '';
                    while (i < len && src[i] !== q) {
                        if (src[i] === '\\' && i + 1 < len) {
                            const n = src[++i];
                            if (n === 'n') out += '\n';
                            else if (n === 'r') out += '\r';
                            else if (n === 't') out += '\t';
                            else if (n === 'a') out += '\x07';
                            else if (n === 'b') out += '\b';
                            else if (n === 'f') out += '\f';
                            else if (n === 'v') out += '\v';
                            else if (n === '\r') { if (src[i + 1] === '\n') i++; out += '\n'; }
                            else if (n === '\n') out += '\n';
                            else if (n === 'z') { while (i + 1 < len && /\s/.test(src[i + 1])) i++; }
                            else if (n === 'x' && /^[0-9a-fA-F]{2}/.test(src.slice(i + 1, i + 3))) {
                                out += String.fromCharCode(parseInt(src.slice(i + 1, i + 3), 16));
                                i += 2;
                            } else if (n === 'u' && src[i + 1] === '{') {
                                const endU = src.indexOf('}', i + 2);
                                if (endU > i + 2) {
                                    out += String.fromCodePoint(parseInt(src.slice(i + 2, endU), 16));
                                    i = endU;
                                }
                            } else if (/[0-9]/.test(n)) {
                                let digits = n;
                                if (/[0-9]/.test(src[i + 1] || '')) digits += src[++i];
                                if (/[0-9]/.test(src[i + 1] || '')) digits += src[++i];
                                out += String.fromCharCode(parseInt(digits, 10));
                            } else {
                                out += n;
                            }
                            i++;
                        } else {
                            out += src[i++];
                        }
                    }
                    if (src[i] === q) i++;
                    tokens.push({ t: 'str', v: out });
                    continue;
                }
                if (/[0-9]/.test(c) || (c === '.' && /[0-9]/.test(src[i + 1] || ''))) {
                    const hex = src.slice(i).match(/^0[xX][0-9a-fA-F]+/);
                    if (hex) {
                        tokens.push({ t: 'num', v: parseInt(hex[0], 16) });
                        i += hex[0].length;
                        continue;
                    }
                    const num = src.slice(i).match(/^(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/);
                    if (num) {
                        tokens.push({ t: 'num', v: Number(num[0]) });
                        i += num[0].length;
                        continue;
                    }
                }
                if (/[a-zA-Z_]/.test(c)) {
                    let j = i + 1;
                    while (j < len && /[a-zA-Z0-9_]/.test(src[j])) j++;
                    const w = src.slice(i, j);
                    tokens.push({ t: keywords.has(w) ? 'kw' : 'id', v: w });
                    i = j;
                    continue;
                }
                const three = src.slice(i, i + 3);
                if (three === '...') {
                    tokens.push({ t: 'op', v: '...' });
                    i += 3;
                    continue;
                }
                const two = src.slice(i, i + 2);
                if (two === '..' || two === '==' || two === '~=' || two === '<=' || two === '>=' || two === '//' || two === '<<' || two === '>>') {
                    tokens.push({ t: 'op', v: two });
                    i += 2;
                    continue;
                }
                tokens.push({ t: 'op', v: c });
                i++;
            }
            tokens.push({ t: 'eof', v: '' });
            return tokens;
        }

        function parseLua(src) {
            const toks = tokenizeLua(src);
            let pos = 0;
            const peek = (offset = 0) => toks[Math.min(pos + offset, toks.length - 1)];
            const at = (t, v) => {
                const tk = peek();
                return tk.t === t && (v === undefined || tk.v === v);
            };
            const consume = (t, v) => {
                const tk = peek();
                if (t && tk.t !== t) throw new Error(`Lua parse error: expected ${t} ${v || ''}, got ${tk.t} '${tk.v}'`);
                if (v !== undefined && tk.v !== v) throw new Error(`Lua parse error: expected '${v}', got '${tk.v}'`);
                pos++;
                return tk;
            };
            const tryOp = (v) => {
                if (at('op', v)) { pos++; return true; }
                return false;
            };
            const tryKw = (v) => {
                if (at('kw', v)) { pos++; return true; }
                return false;
            };

            function parseBlock(stopKws) {
                const stmts = [];
                while (!at('eof') && !(peek().t === 'kw' && stopKws.has(peek().v))) {
                    while (tryOp(';')) {}
                    if (at('eof') || (peek().t === 'kw' && stopKws.has(peek().v))) break;
                    const st = parseStmt();
                    if (st) stmts.push(st);
                    if (st && st.type === 'return') {
                        while (tryOp(';')) {}
                        break;
                    }
                }
                return stmts;
            }

            function parseNameList() {
                const names = [consume('id').v];
                while (at('op', ',') && peek(1).t === 'id') {
                    pos++;
                    names.push(consume('id').v);
                }
                return names;
            }

            function parseExprList() {
                const exprs = [parseExpr()];
                while (tryOp(',')) exprs.push(parseExpr());
                return exprs;
            }

            function parseParams() {
                consume('op', '(');
                const params = [];
                let vararg = false;
                if (!at('op', ')')) {
                    while (true) {
                        if (tryOp('...')) {
                            vararg = true;
                            break;
                        }
                        params.push(consume('id').v);
                        if (!tryOp(',')) break;
                    }
                }
                consume('op', ')');
                return { params, vararg };
            }

            function parseFuncBody(addSelf = false) {
                const { params, vararg } = parseParams();
                const finalParams = addSelf ? ['self', ...params] : params;
                const body = parseBlock(new Set(['end']));
                consume('kw', 'end');
                return { type: 'funcExpr', params: finalParams, vararg, body };
            }

            function parseTable() {
                consume('op', '{');
                const fields = [];
                while (!at('op', '}')) {
                    if (tryOp('[')) {
                        const key = parseExpr();
                        consume('op', ']');
                        consume('op', '=');
                        fields.push({ key, val: parseExpr() });
                    } else if (peek().t === 'id' && peek(1).t === 'op' && peek(1).v === '=') {
                        const keyName = consume('id').v;
                        consume('op', '=');
                        fields.push({ key: { type: 'lit', val: keyName }, val: parseExpr() });
                    } else {
                        fields.push({ key: null, val: parseExpr() });
                    }
                    if (!tryOp(',') && !tryOp(';')) break;
                }
                consume('op', '}');
                return { type: 'table', fields };
            }

            function parsePrimary() {
                const tk = peek();
                if (tryOp('(')) {
                    const expr = parseExpr();
                    consume('op', ')');
                    return { type: 'paren', expr };
                }
                if (tk.t === 'id') {
                    pos++;
                    return { type: 'var', name: tk.v };
                }
                throw new Error(`Lua parse error: unexpected token '${tk.v}'`);
            }

            function parseCallArgs() {
                if (at('op', '(')) {
                    pos++;
                    const args = at('op', ')') ? [] : parseExprList();
                    consume('op', ')');
                    return args;
                }
                if (at('op', '{')) return [parseTable()];
                if (at('str')) return [{ type: 'lit', val: consume('str').v }];
                throw new Error(`Lua parse error: expected call args, got '${peek().v}'`);
            }

            function parseSuffixed() {
                let node = parsePrimary();
                while (true) {
                    if (tryOp('.')) {
                        const prop = consume('id').v;
                        node = { type: 'index', obj: node, key: { type: 'lit', val: prop } };
                    } else if (tryOp('[')) {
                        const key = parseExpr();
                        consume('op', ']');
                        node = { type: 'index', obj: node, key };
                    } else if (tryOp(':')) {
                        const method = consume('id').v;
                        const args = parseCallArgs();
                        node = { type: 'methodCall', obj: node, method, args };
                    } else if (at('op', '(') || at('op', '{') || at('str')) {
                        const args = parseCallArgs();
                        node = { type: 'call', fn: node, args };
                    } else {
                        break;
                    }
                }
                return node;
            }

            function parseSimpleExpr() {
                const tk = peek();
                if (tk.t === 'num' || tk.t === 'str') { pos++; return { type: 'lit', val: tk.v }; }
                if (tryKw('nil')) return { type: 'lit', val: null };
                if (tryKw('true')) return { type: 'lit', val: true };
                if (tryKw('false')) return { type: 'lit', val: false };
                if (tryOp('...')) return { type: 'vararg' };
                if (tryKw('function')) return parseFuncBody(false);
                if (at('op', '{')) return parseTable();
                return parseSuffixed();
            }

            const BIN_PREC = {
                or: [1, 1],
                and: [2, 2],
                '<': [3, 3], '>': [3, 3], '<=': [3, 3], '>=': [3, 3], '~=': [3, 3], '==': [3, 3],
                '|': [4, 4],
                '~': [5, 5],
                '&': [6, 6],
                '<<': [7, 7], '>>': [7, 7],
                '..': [8, 7],
                '+': [10, 10], '-': [10, 10],
                '*': [11, 11], '/': [11, 11], '//': [11, 11], '%': [11, 11],
                '^': [14, 13],
            };

            function parseSubExpr(minPrec) {
                let left;
                const tk = peek();
                if (tk.t === 'kw' && tk.v === 'not') {
                    pos++;
                    left = { type: 'unary', op: 'not', arg: parseSubExpr(12) };
                } else if (tk.t === 'op' && (tk.v === '-' || tk.v === '#' || tk.v === '~')) {
                    pos++;
                    left = { type: 'unary', op: tk.v, arg: parseSubExpr(12) };
                } else {
                    left = parseSimpleExpr();
                }

                while (true) {
                    const opTk = peek();
                    const opName = (opTk.t === 'op' || opTk.t === 'kw') ? opTk.v : '';
                    const prec = BIN_PREC[opName];
                    if (!prec || prec[0] < minPrec) break;
                    pos++;
                    const right = parseSubExpr(prec[1]);
                    left = { type: 'binary', op: opName, left, right };
                }
                return left;
            }

            function parseExpr() {
                return parseSubExpr(1);
            }

            function parseStmt() {
                if (tryKw('do')) {
                    const body = parseBlock(new Set(['end']));
                    consume('kw', 'end');
                    return { type: 'do', body };
                }
                if (tryKw('while')) {
                    const cond = parseExpr();
                    consume('kw', 'do');
                    const body = parseBlock(new Set(['end']));
                    consume('kw', 'end');
                    return { type: 'while', cond, body };
                }
                if (tryKw('repeat')) {
                    const body = parseBlock(new Set(['until']));
                    consume('kw', 'until');
                    const cond = parseExpr();
                    return { type: 'repeat', body, cond };
                }
                if (tryKw('if')) {
                    const branches = [];
                    const cond0 = parseExpr();
                    consume('kw', 'then');
                    const body0 = parseBlock(new Set(['elseif', 'else', 'end']));
                    branches.push({ cond: cond0, body: body0 });
                    while (tryKw('elseif')) {
                        const c = parseExpr();
                        consume('kw', 'then');
                        const b = parseBlock(new Set(['elseif', 'else', 'end']));
                        branches.push({ cond: c, body: b });
                    }
                    let elseBody = null;
                    if (tryKw('else')) {
                        elseBody = parseBlock(new Set(['end']));
                    }
                    consume('kw', 'end');
                    return { type: 'if', branches, elseBody };
                }
                if (tryKw('for')) {
                    const firstVar = consume('id').v;
                    if (tryOp('=')) {
                        const start = parseExpr();
                        consume('op', ',');
                        const limit = parseExpr();
                        const step = tryOp(',') ? parseExpr() : { type: 'lit', val: 1 };
                        consume('kw', 'do');
                        const body = parseBlock(new Set(['end']));
                        consume('kw', 'end');
                        return { type: 'forNum', varName: firstVar, start, limit, step, body };
                    }
                    const names = [firstVar];
                    while (tryOp(',')) names.push(consume('id').v);
                    consume('kw', 'in');
                    const iters = parseExprList();
                    consume('kw', 'do');
                    const body = parseBlock(new Set(['end']));
                    consume('kw', 'end');
                    return { type: 'forIn', names, iters, body };
                }
                if (tryKw('function')) {
                    let target = { type: 'var', name: consume('id').v };
                    let isMethod = false;
                    while (tryOp('.')) {
                        const prop = consume('id').v;
                        target = { type: 'index', obj: target, key: { type: 'lit', val: prop } };
                    }
                    if (tryOp(':')) {
                        const prop = consume('id').v;
                        target = { type: 'index', obj: target, key: { type: 'lit', val: prop } };
                        isMethod = true;
                    }
                    const fnExpr = parseFuncBody(isMethod);
                    return { type: 'assign', targets: [target], values: [fnExpr] };
                }
                if (tryKw('local')) {
                    if (tryKw('function')) {
                        const name = consume('id').v;
                        const fnExpr = parseFuncBody(false);
                        return { type: 'local', names: [name], values: [fnExpr], isFuncDecl: true };
                    }
                    const names = parseNameList();
                    const values = tryOp('=') ? parseExprList() : [];
                    return { type: 'local', names, values };
                }
                if (tryKw('return')) {
                    const stop = at('eof') || at('op', ';') || (peek().t === 'kw' && (peek().v === 'end' || peek().v === 'else' || peek().v === 'elseif' || peek().v === 'until'));
                    const values = stop ? [] : parseExprList();
                    return { type: 'return', values };
                }
                if (tryKw('break')) {
                    return { type: 'break' };
                }
                const first = parseSuffixed();
                if (first.type === 'call' || first.type === 'methodCall') {
                    return { type: 'exprStmt', expr: first };
                }
                const targets = [first];
                while (tryOp(',')) {
                    const nxt = parseSuffixed();
                    if (nxt.type === 'call' || nxt.type === 'methodCall') {
                        throw new Error('Lua parse error: syntax error in assignment');
                    }
                    targets.push(nxt);
                }
                consume('op', '=');
                const values = parseExprList();
                return { type: 'assign', targets, values };
            }

            return parseBlock(new Set());
        }

        async function executeRisuLuaTrigger(luaCodes, triggerName, hostApi) {
            const MAX_STEPS = 500000;
            let steps = 0;

            const makeScope = (parent, isVararg = false, varargList = []) => ({
                vars: Object.create(null),
                parent,
                varargList: isVararg ? varargList : (parent ? parent.varargList : []),
            });
            const resolveVar = (scope, name) => {
                let cur = scope;
                while (cur) {
                    if (Object.prototype.hasOwnProperty.call(cur.vars, name)) return cur.vars[name];
                    cur = cur.parent;
                }
                return null;
            };
            const assignVar = (scope, name, val) => {
                let cur = scope;
                while (cur) {
                    if (Object.prototype.hasOwnProperty.call(cur.vars, name)) {
                        cur.vars[name] = val;
                        return;
                    }
                    if (!cur.parent) {
                        cur.vars[name] = val;
                        return;
                    }
                    cur = cur.parent;
                }
            };

            const rootEnv = makeScope(null);
            const strLib = new LuaTable();
            strLib.set('len', (s) => luaToStr(s).length);
            strLib.set('lower', (s) => luaToStr(s).toLowerCase());
            strLib.set('upper', (s) => luaToStr(s).toUpperCase());
            strLib.set('rep', (s, n) => luaToStr(s).repeat(Math.max(0, Math.trunc(Number(n) || 0))));
            strLib.set('sub', (s, i, j) => {
                const str = luaToStr(s);
                const len = str.length;
                let a = Math.trunc(Number(i) || 1);
                let b = j === null || j === undefined ? len : Math.trunc(Number(j));
                if (a < 0) a = len + a + 1;
                if (b < 0) b = len + b + 1;
                a = Math.max(1, a);
                b = Math.min(len, b);
                if (a > b) return '';
                return str.slice(a - 1, b);
            });
            strLib.set('byte', (s, i = 1) => {
                const str = luaToStr(s);
                let idx = Math.trunc(Number(i) || 1);
                if (idx < 0) idx = str.length + idx + 1;
                if (idx < 1 || idx > str.length) return null;
                return str.charCodeAt(idx - 1);
            });
            strLib.set('char', (...codes) => String.fromCharCode(...codes.map((c) => Number(c) || 0)));
            strLib.set('format', (fmt, ...args) => luaStringFormat(fmt, args));
            strLib.set('find', (s, pat, init = 1, plain = false) => {
                const str = luaToStr(s);
                let start = Math.trunc(Number(init) || 1);
                if (start < 0) start = Math.max(1, str.length + start + 1);
                if (plain) {
                    const p = luaToStr(pat);
                    const idx = str.indexOf(p, start - 1);
                    if (idx < 0) return null;
                    return new LuaMultiRet([idx + 1, idx + p.length]);
                }
                const rx = luaPatternToRegExp(pat, false);
                const slice = str.slice(Math.max(0, start - 1));
                const m = rx.exec(slice);
                if (!m) return null;
                const sIdx = (start - 1) + m.index + 1;
                const eIdx = sIdx + m[0].length - 1;
                const caps = m.slice(1).map((x) => (x === undefined ? null : x));
                return new LuaMultiRet([sIdx, eIdx, ...caps]);
            });
            strLib.set('match', (s, pat, init = 1) => {
                const str = luaToStr(s);
                let start = Math.trunc(Number(init) || 1);
                if (start < 0) start = Math.max(1, str.length + start + 1);
                const rx = luaPatternToRegExp(pat, false);
                const m = rx.exec(str.slice(Math.max(0, start - 1)));
                if (!m) return null;
                if (m.length > 1) return new LuaMultiRet(m.slice(1).map((x) => (x === undefined ? null : x)));
                return m[0];
            });
            strLib.set('gmatch', (s, pat) => {
                const str = luaToStr(s);
                const rx = luaPatternToRegExp(pat, true);
                const all = [];
                let m;
                while ((m = rx.exec(str)) !== null) {
                    if (m[0].length === 0) rx.lastIndex++;
                    all.push(m.length > 1 ? new LuaMultiRet(m.slice(1).map((x) => (x === undefined ? null : x))) : m[0]);
                }
                let idx = 0;
                return () => (idx < all.length ? all[idx++] : null);
            });
            strLib.set('gsub', async (s, pat, repl, maxSub) => {
                const str = luaToStr(s);
                const rx = luaPatternToRegExp(pat, true);
                const limit = maxSub === null || maxSub === undefined ? Infinity : Math.max(0, Math.trunc(Number(maxSub) || 0));
                let count = 0;
                let out = '';
                let last = 0;
                let m;
                while (count < limit && (m = rx.exec(str)) !== null) {
                    out += str.slice(last, m.index);
                    const full = m[0];
                    const caps = m.slice(1);
                    let repVal = null;
                    if (typeof repl === 'function') {
                        repVal = luaFirstVal(await repl(...(caps.length ? caps : [full])));
                    } else if (repl instanceof LuaTable) {
                        repVal = repl.get(caps.length ? caps[0] : full);
                    } else {
                        repVal = luaToStr(repl).replace(/%([0-9%])/g, (_, d) => {
                            if (d === '%') return '%';
                            const n = parseInt(d, 10);
                            return n === 0 ? full : (caps[n - 1] ?? '');
                        });
                    }
                    out += (repVal === null || repVal === undefined || repVal === false) ? full : luaToStr(repVal);
                    count++;
                    last = m.index + full.length;
                    if (full.length === 0) rx.lastIndex++;
                }
                out += str.slice(last);
                return new LuaMultiRet([out, count]);
            });

            const tblLib = new LuaTable();
            tblLib.set('insert', (tbl, posOrVal, maybeVal) => {
                if (!(tbl instanceof LuaTable)) return;
                const len = tbl.length();
                if (maybeVal === undefined) {
                    tbl.set(len + 1, posOrVal);
                } else {
                    const p = Math.max(1, Math.min(len + 1, Math.trunc(Number(posOrVal) || (len + 1))));
                    for (let i = len; i >= p; i--) tbl.set(i + 1, tbl.get(i));
                    tbl.set(p, maybeVal);
                }
            });
            tblLib.set('remove', (tbl, posArg) => {
                if (!(tbl instanceof LuaTable)) return null;
                const len = tbl.length();
                if (len === 0) return null;
                const p = posArg === null || posArg === undefined ? len : Math.trunc(Number(posArg) || len);
                const removed = tbl.get(p);
                for (let i = p; i < len; i++) tbl.set(i, tbl.get(i + 1));
                tbl.set(len, null);
                return removed;
            });
            tblLib.set('concat', (tbl, sep = '', i = 1, j) => {
                if (!(tbl instanceof LuaTable)) return '';
                const s = sep === null || sep === undefined ? '' : luaToStr(sep);
                const start = Math.trunc(Number(i) || 1);
                const end = j === null || j === undefined ? tbl.length() : Math.trunc(Number(j));
                const arr = [];
                for (let k = start; k <= end; k++) arr.push(luaToStr(tbl.get(k)));
                return arr.join(s);
            });
            tblLib.set('sort', async (tbl, comp) => {
                if (!(tbl instanceof LuaTable)) return;
                const len = tbl.length();
                const arr = [];
                for (let i = 1; i <= len; i++) arr.push(tbl.get(i));
                if (typeof comp === 'function') {
                    for (let i = 1; i < arr.length; i++) {
                        const cur = arr[i];
                        let j = i - 1;
                        while (j >= 0 && luaIsTruthy(luaFirstVal(await comp(cur, arr[j])))) {
                            arr[j + 1] = arr[j];
                            j--;
                        }
                        arr[j + 1] = cur;
                    }
                } else {
                    arr.sort((a, b) => (typeof a === 'number' && typeof b === 'number' ? a - b : luaToStr(a).localeCompare(luaToStr(b))));
                }
                for (let i = 1; i <= len; i++) tbl.set(i, arr[i - 1]);
            });
            tblLib.set('unpack', (tbl, i = 1, j) => {
                if (!(tbl instanceof LuaTable)) return new LuaMultiRet([]);
                const start = Math.trunc(Number(i) || 1);
                const end = j === null || j === undefined ? tbl.length() : Math.trunc(Number(j));
                const vals = [];
                for (let k = start; k <= end; k++) vals.push(tbl.get(k));
                return new LuaMultiRet(vals);
            });
            tblLib.set('shuffle', (tbl) => {
                if (!(tbl instanceof LuaTable)) return tbl;
                const len = tbl.length();
                for (let i = len; i >= 2; i--) {
                    const j = Math.floor(Math.random() * i) + 1;
                    const tmp = tbl.get(i);
                    tbl.set(i, tbl.get(j));
                    tbl.set(j, tmp);
                }
                return tbl;
            });
            tblLib.set('copy', (tbl) => {
                if (!(tbl instanceof LuaTable)) return tbl;
                const c = new LuaTable();
                for (const [k, v] of tbl.map.entries()) c.set(k, v);
                return c;
            });
            tblLib.set('contains', (tbl, val) => {
                if (!(tbl instanceof LuaTable)) return false;
                for (const v of tbl.map.values()) {
                    if (v === val) return true;
                }
                return false;
            });

            const mathLib = new LuaTable();
            mathLib.set('floor', (n) => Math.floor(Number(n) || 0));
            mathLib.set('ceil', (n) => Math.ceil(Number(n) || 0));
            mathLib.set('abs', (n) => Math.abs(Number(n) || 0));
            mathLib.set('sqrt', (n) => Math.sqrt(Number(n) || 0));
            mathLib.set('pow', (a, b) => Math.pow(Number(a) || 0, Number(b) || 0));
            mathLib.set('max', (...xs) => Math.max(...xs.map(Number)));
            mathLib.set('min', (...xs) => Math.min(...xs.map(Number)));
            mathLib.set('random', (m, n) => {
                if (m === null || m === undefined) return Math.random();
                if (n === null || n === undefined) return Math.floor(Math.random() * Math.trunc(Number(m))) + 1;
                const a = Math.trunc(Number(m));
                const b = Math.trunc(Number(n));
                return Math.floor(Math.random() * (b - a + 1)) + a;
            });
            mathLib.set('pi', Math.PI);
            mathLib.set('huge', Infinity);

            const pairsFn = (tbl) => {
                const entries = tbl instanceof LuaTable ? Array.from(tbl.map.entries()) : [];
                let idx = 0;
                const iter = () => {
                    if (idx >= entries.length) return null;
                    const [k, v] = entries[idx++];
                    return new LuaMultiRet([k, v]);
                };
                return new LuaMultiRet([iter, tbl, null]);
            };
            const ipairsFn = (tbl) => {
                const iter = (_t, cur) => {
                    const nxt = (Number(cur) || 0) + 1;
                    if (!(tbl instanceof LuaTable)) return null;
                    const v = tbl.get(nxt);
                    if (v === null || v === undefined) return null;
                    return new LuaMultiRet([nxt, v]);
                };
                return new LuaMultiRet([iter, tbl, 0]);
            };

            const luaValToJsForJson = (val, depth = 0) => {
                if (val === null || val === undefined || depth > 12) return null;
                if (val instanceof LuaTable) {
                    const arrLen = val.length();
                    if (arrLen > 0 && arrLen === val.map.size) {
                        const arr = [];
                        for (let i = 1; i <= arrLen; i++) arr.push(luaValToJsForJson(val.get(i), depth + 1));
                        return arr;
                    }
                    const obj = {};
                    for (const [k, v] of val.map.entries()) {
                        obj[String(k)] = luaValToJsForJson(v, depth + 1);
                    }
                    return obj;
                }
                return val;
            };
            const jsonLib = new LuaTable();
            jsonLib.set('encode', (v) => JSON.stringify(luaValToJsForJson(v)));
            jsonLib.set('decode', (s) => {
                try {
                    return toLuaValue(JSON.parse(String(s ?? '')));
                } catch (_) {
                    return null;
                }
            });

            const utf8Lib = new LuaTable();
            utf8Lib.set('len', (s) => Array.from(luaToStr(s)).length);
            utf8Lib.set('sub', (s, i, j) => {
                const chars = Array.from(luaToStr(s));
                const start = Math.max(1, Number(i) || 1);
                const end = j === undefined || j === null ? chars.length : (Number(j) < 0 ? chars.length + Number(j) + 1 : Number(j));
                return chars.slice(start - 1, Math.max(0, end)).join('');
            });
            utf8Lib.set('codes', (s) => {
                const chars = Array.from(luaToStr(s));
                let idx = 0;
                const iter = () => {
                    if (idx >= chars.length) return null;
                    const ch = chars[idx];
                    const bytePos = idx + 1;
                    idx += 1;
                    return new LuaMultiRet([bytePos, ch.codePointAt(0) || 0]);
                };
                return new LuaMultiRet([iter, null, null]);
            });
            const osLib = new LuaTable();
            osLib.set('time', () => Math.floor(Date.now() / 1000));
            osLib.set('clock', () => Number((Date.now() / 1000).toFixed(3)));
            osLib.set('date', (fmt) => {
                const d = new Date();
                if (!fmt || fmt === '*t') {
                    return toLuaValue({ year: d.getFullYear(), month: d.getMonth() + 1, day: d.getDate(), hour: d.getHours(), min: d.getMinutes(), sec: d.getSeconds() });
                }
                return d.toISOString();
            });

            rootEnv.vars.string = strLib;
            rootEnv.vars.table = tblLib;
            rootEnv.vars.math = mathLib;
            rootEnv.vars.json = jsonLib;
            rootEnv.vars.utf8 = utf8Lib;
            rootEnv.vars.os = osLib;
            rootEnv.vars.require = (modName) => {
                const name = String(modName || '').trim().toLowerCase();
                if (name === 'json' || name === 'dkjson' || name === 'cjson' || name === 'rxi.json') return jsonLib;
                if (name === 'math') return mathLib;
                if (name === 'string') return strLib;
                if (name === 'table') return tblLib;
                if (name === 'utf8') return utf8Lib;
                if (name === 'os') return osLib;
                return new LuaTable();
            };
            rootEnv.vars.tostring = (v) => luaToStr(v);
            rootEnv.vars.tonumber = (v, base) => {
                if (typeof v === 'number') return v;
                const s = String(v ?? '').trim();
                if (!s) return null;
                const n = base ? parseInt(s, Number(base)) : Number(s);
                return Number.isFinite(n) ? n : null;
            };
            rootEnv.vars.type = (v) => {
                if (v === null || v === undefined) return 'nil';
                if (typeof v === 'boolean') return 'boolean';
                if (typeof v === 'number') return 'number';
                if (typeof v === 'string') return 'string';
                if (typeof v === 'function') return 'function';
                if (v instanceof LuaTable) return 'table';
                return 'userdata';
            };
            rootEnv.vars.pairs = pairsFn;
            rootEnv.vars.ipairs = ipairsFn;
            rootEnv.vars.next = (tbl, key) => {
                if (!(tbl instanceof LuaTable)) return null;
                const entries = Array.from(tbl.map.entries());
                if (key === null || key === undefined) {
                    return entries.length ? new LuaMultiRet(entries[0]) : null;
                }
                const i = entries.findIndex(([k]) => k === key);
                if (i >= 0 && i + 1 < entries.length) return new LuaMultiRet(entries[i + 1]);
                return null;
            };
            rootEnv.vars.unpack = tblLib.get('unpack');
            rootEnv.vars.select = (idx, ...args) => {
                if (idx === '#') return args.length;
                const n = Math.trunc(Number(idx) || 1);
                if (n < 1) return null;
                return new LuaMultiRet(args.slice(n - 1));
            };
            rootEnv.vars.pcall = async (fn, ...args) => {
                try {
                    const res = await fn(...args);
                    if (res instanceof LuaMultiRet) return new LuaMultiRet([true, ...res.vals]);
                    return new LuaMultiRet([true, res === undefined ? null : res]);
                } catch (err) {
                    if (err instanceof LuaPromptPause) throw err;
                    return new LuaMultiRet([false, err && err.message ? err.message : String(err)]);
                }
            };
            rootEnv.vars.error = (msg) => { throw new Error(luaToStr(msg)); };
            rootEnv.vars.assert = (cond, msg) => {
                if (!luaIsTruthy(cond)) throw new Error(msg ? luaToStr(msg) : 'assertion failed');
                return cond;
            };
            rootEnv.vars.async = (fn) => async (...args) => fn(...args);
            rootEnv.vars.print = () => {};
            rootEnv.vars.log = () => {};

            for (const [k, fn] of Object.entries(hostApi || {})) {
                rootEnv.vars[k] = fn;
            }

            async function evalExprRaw(node, scope) {
                if (++steps > MAX_STEPS) throw new Error('Lua step budget exceeded');
                switch (node.type) {
                    case 'lit': return node.val;
                    case 'var': return resolveVar(scope, node.name);
                    case 'vararg': return new LuaMultiRet(scope.varargList || []);
                    case 'paren': return luaFirstVal(await evalExprRaw(node.expr, scope));
                    case 'table': {
                        const tbl = new LuaTable();
                        let arrIdx = 1;
                        for (let i = 0; i < node.fields.length; i++) {
                            const f = node.fields[i];
                            if (f.key === null) {
                                const v = await evalExprRaw(f.val, scope);
                                if (v instanceof LuaMultiRet && i === node.fields.length - 1) {
                                    for (const item of v.vals) tbl.set(arrIdx++, item);
                                } else {
                                    tbl.set(arrIdx++, luaFirstVal(v));
                                }
                            } else {
                                const k = luaFirstVal(await evalExprRaw(f.key, scope));
                                const v = luaFirstVal(await evalExprRaw(f.val, scope));
                                tbl.set(k, v);
                            }
                        }
                        return tbl;
                    }
                    case 'funcExpr': {
                        return async (...callArgs) => {
                            const fnScope = makeScope(scope, node.vararg, callArgs.slice(node.params.length));
                            for (let i = 0; i < node.params.length; i++) {
                                fnScope.vars[node.params[i]] = callArgs[i] === undefined ? null : callArgs[i];
                            }
                            try {
                                await execStmts(node.body, fnScope);
                                return null;
                            } catch (sig) {
                                if (sig instanceof LuaReturnSignal) {
                                    if (sig.vals.length === 0) return null;
                                    if (sig.vals.length === 1) return sig.vals[0];
                                    return new LuaMultiRet(sig.vals);
                                }
                                throw sig;
                            }
                        };
                    }
                    case 'index': {
                        const obj = luaFirstVal(await evalExprRaw(node.obj, scope));
                        const key = luaFirstVal(await evalExprRaw(node.key, scope));
                        if (obj instanceof LuaTable) return obj.get(key);
                        if (typeof obj === 'string') return strLib.get(key);
                        if (obj && typeof obj === 'object') return obj[key] ?? null;
                        return null;
                    }
                    case 'call': {
                        const fn = luaFirstVal(await evalExprRaw(node.fn, scope));
                        if (typeof fn !== 'function') {
                            const fnLabel = node.fn && node.fn.type === 'var' ? node.fn.name : (node.fn && node.fn.key && node.fn.key.val ? String(node.fn.key.val) : (node.fn && node.fn.type));
                            const typeDesc = fn === null || fn === undefined ? 'nil' : (fn instanceof LuaTable ? 'table' : typeof fn);
                            throw new Error(`Attempt to call '${fnLabel}' (${typeDesc})`);
                        }
                        const rawArgs = [];
                        for (const a of node.args) rawArgs.push(await evalExprRaw(a, scope));
                        const args = luaExpandVals(rawArgs);
                        return await fn(...args);
                    }
                    case 'methodCall': {
                        const obj = luaFirstVal(await evalExprRaw(node.obj, scope));
                        if (node.method === 'await') {
                            return await obj;
                        }
                        let methodFn = null;
                        if (typeof obj === 'string') methodFn = strLib.get(node.method);
                        else if (obj instanceof LuaTable) methodFn = obj.get(node.method);
                        else if (obj && typeof obj === 'object') methodFn = obj[node.method];
                        if (typeof methodFn !== 'function') {
                            throw new Error(`Attempt to call method '${node.method}' (nil)`);
                        }
                        const rawArgs = [];
                        for (const a of node.args) rawArgs.push(await evalExprRaw(a, scope));
                        const args = luaExpandVals(rawArgs);
                        return await methodFn(obj, ...args);
                    }
                    case 'unary': {
                        const v = luaFirstVal(await evalExprRaw(node.arg, scope));
                        if (node.op === 'not') return !luaIsTruthy(v);
                        if (node.op === '#') {
                            if (typeof v === 'string') return v.length;
                            if (v instanceof LuaTable) return v.length();
                            return 0;
                        }
                        if (node.op === '-') return -luaToNum(v);
                        if (node.op === '~') return ~Math.trunc(luaToNum(v));
                        return null;
                    }
                    case 'binary': {
                        if (node.op === 'and') {
                            const l = luaFirstVal(await evalExprRaw(node.left, scope));
                            return luaIsTruthy(l) ? luaFirstVal(await evalExprRaw(node.right, scope)) : l;
                        }
                        if (node.op === 'or') {
                            const l = luaFirstVal(await evalExprRaw(node.left, scope));
                            return luaIsTruthy(l) ? l : luaFirstVal(await evalExprRaw(node.right, scope));
                        }
                        const l = luaFirstVal(await evalExprRaw(node.left, scope));
                        const r = luaFirstVal(await evalExprRaw(node.right, scope));
                        switch (node.op) {
                            case '..': return luaToStr(l) + luaToStr(r);
                            case '==': return l === r;
                            case '~=': return l !== r;
                            case '<': return (typeof l === 'string' && typeof r === 'string') ? (l < r) : (luaToNum(l) < luaToNum(r));
                            case '>': return (typeof l === 'string' && typeof r === 'string') ? (l > r) : (luaToNum(l) > luaToNum(r));
                            case '<=': return (typeof l === 'string' && typeof r === 'string') ? (l <= r) : (luaToNum(l) <= luaToNum(r));
                            case '>=': return (typeof l === 'string' && typeof r === 'string') ? (l >= r) : (luaToNum(l) >= luaToNum(r));
                            case '+': return luaToNum(l) + luaToNum(r);
                            case '-': return luaToNum(l) - luaToNum(r);
                            case '*': return luaToNum(l) * luaToNum(r);
                            case '/': return luaToNum(l) / luaToNum(r);
                            case '//': return Math.floor(luaToNum(l) / luaToNum(r));
                            case '%': {
                                const a = luaToNum(l), b = luaToNum(r);
                                return a - Math.floor(a / b) * b;
                            }
                            case '^': return Math.pow(luaToNum(l), luaToNum(r));
                            case '&': return Math.trunc(luaToNum(l)) & Math.trunc(luaToNum(r));
                            case '|': return Math.trunc(luaToNum(l)) | Math.trunc(luaToNum(r));
                            case '~': return Math.trunc(luaToNum(l)) ^ Math.trunc(luaToNum(r));
                            case '<<': return Math.trunc(luaToNum(l)) << Math.trunc(luaToNum(r));
                            case '>>': return Math.trunc(luaToNum(l)) >> Math.trunc(luaToNum(r));
                            default: return null;
                        }
                    }
                    default:
                        return null;
                }
            }

            async function evalList(exprs, scope) {
                const raw = [];
                for (const e of exprs) raw.push(await evalExprRaw(e, scope));
                return luaExpandVals(raw);
            }

            async function execStmts(stmts, scope) {
                for (const st of stmts) {
                    if (++steps > MAX_STEPS) throw new Error('Lua step budget exceeded');
                    switch (st.type) {
                        case 'do':
                            await execStmts(st.body, makeScope(scope));
                            break;
                        case 'local': {
                            if (st.isFuncDecl) {
                                scope.vars[st.names[0]] = null;
                                scope.vars[st.names[0]] = luaFirstVal(await evalExprRaw(st.values[0], scope));
                            } else {
                                const vals = st.values.length ? await evalList(st.values, scope) : [];
                                for (let i = 0; i < st.names.length; i++) {
                                    scope.vars[st.names[i]] = vals[i] === undefined ? null : vals[i];
                                }
                            }
                            break;
                        }
                        case 'assign': {
                            const vals = await evalList(st.values, scope);
                            const pairsToSet = [];
                            for (let i = 0; i < st.targets.length; i++) {
                                const tgt = st.targets[i];
                                const val = vals[i] === undefined ? null : vals[i];
                                if (tgt.type === 'var') {
                                    pairsToSet.push({ kind: 'var', name: tgt.name, val });
                                } else if (tgt.type === 'index') {
                                    const obj = luaFirstVal(await evalExprRaw(tgt.obj, scope));
                                    const key = luaFirstVal(await evalExprRaw(tgt.key, scope));
                                    pairsToSet.push({ kind: 'index', obj, key, val });
                                }
                            }
                            for (const pSet of pairsToSet) {
                                if (pSet.kind === 'var') assignVar(scope, pSet.name, pSet.val);
                                else if (pSet.obj instanceof LuaTable) pSet.obj.set(pSet.key, pSet.val);
                            }
                            break;
                        }
                        case 'exprStmt':
                            await evalExprRaw(st.expr, scope);
                            break;
                        case 'if': {
                            let ran = false;
                            for (const br of st.branches) {
                                if (luaIsTruthy(luaFirstVal(await evalExprRaw(br.cond, scope)))) {
                                    await execStmts(br.body, makeScope(scope));
                                    ran = true;
                                    break;
                                }
                            }
                            if (!ran && st.elseBody) await execStmts(st.elseBody, makeScope(scope));
                            break;
                        }
                        case 'while': {
                            while (luaIsTruthy(luaFirstVal(await evalExprRaw(st.cond, scope)))) {
                                try {
                                    await execStmts(st.body, makeScope(scope));
                                } catch (sig) {
                                    if (sig instanceof LuaBreakSignal) break;
                                    throw sig;
                                }
                            }
                            break;
                        }
                        case 'repeat': {
                            while (true) {
                                const rScope = makeScope(scope);
                                try {
                                    await execStmts(st.body, rScope);
                                } catch (sig) {
                                    if (sig instanceof LuaBreakSignal) break;
                                    throw sig;
                                }
                                if (luaIsTruthy(luaFirstVal(await evalExprRaw(st.cond, rScope)))) break;
                            }
                            break;
                        }
                        case 'forNum': {
                            const start = luaToNum(luaFirstVal(await evalExprRaw(st.start, scope)));
                            const limit = luaToNum(luaFirstVal(await evalExprRaw(st.limit, scope)));
                            const step = luaToNum(luaFirstVal(await evalExprRaw(st.step, scope)));
                            if (step === 0 || !Number.isFinite(step)) throw new Error('for step is zero');
                            for (let v = start; step >= 0 ? v <= limit : v >= limit; v += step) {
                                const loopScope = makeScope(scope);
                                loopScope.vars[st.varName] = v;
                                try {
                                    await execStmts(st.body, loopScope);
                                } catch (sig) {
                                    if (sig instanceof LuaBreakSignal) break;
                                    throw sig;
                                }
                            }
                            break;
                        }
                        case 'forIn': {
                            const initVals = await evalList(st.iters, scope);
                            const iterFn = initVals[0];
                            const stateVal = initVals[1] === undefined ? null : initVals[1];
                            let varVal = initVals[2] === undefined ? null : initVals[2];
                            if (typeof iterFn !== 'function') break;
                            while (true) {
                                const rawNext = await iterFn(stateVal, varVal);
                                const nextVals = rawNext instanceof LuaMultiRet ? rawNext.vals : [rawNext === undefined ? null : rawNext];
                                if (nextVals[0] === null || nextVals[0] === undefined) break;
                                varVal = nextVals[0];
                                const loopScope = makeScope(scope);
                                for (let i = 0; i < st.names.length; i++) {
                                    loopScope.vars[st.names[i]] = nextVals[i] === undefined ? null : nextVals[i];
                                }
                                try {
                                    await execStmts(st.body, loopScope);
                                } catch (sig) {
                                    if (sig instanceof LuaBreakSignal) break;
                                    throw sig;
                                }
                            }
                            break;
                        }
                        case 'return': {
                            const vals = st.values.length ? await evalList(st.values, scope) : [];
                            throw new LuaReturnSignal(vals);
                        }
                        case 'break':
                            throw new LuaBreakSignal();
                    }
                }
            }

            const combined = Array.isArray(luaCodes) ? luaCodes.join('\n') : String(luaCodes || '');
            if (!combined.trim()) return { ran: false, pause: null };

            const ast = parseLua(combined);
            try {
                await execStmts(ast, rootEnv);
                const targetFn = rootEnv.vars[triggerName];
                if (typeof targetFn !== 'function') {
                    return { ran: false, pause: null };
                }
                await targetFn('risumote_trigger');
                return { ran: true, pause: null };
            } catch (sig) {
                if (sig instanceof LuaPromptPause) {
                    return { ran: true, pause: sig.info };
                }
                if (sig instanceof LuaReturnSignal) {
                    return { ran: true, pause: null };
                }
                throw sig;
            }
        }

