// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        function isCbsTruthy(v) {
            const s = String(v ?? '').trim().toLowerCase();
            return s !== '' && s !== '0' && s !== 'false' && s !== 'null' && s !== 'undefined';
        }

        function evalSimpleExpr(expr) {
            const src = String(expr || '').trim();
            if (!src) return '0';
            let pos = 0;
            const skipWs = () => { while (pos < src.length && /\s/.test(src[pos])) pos++; };
            const peek = () => { skipWs(); return src.slice(pos); };

            function parsePrimary() {
                skipWs();
                if (src[pos] === '(') {
                    pos++;
                    const v = parseOr();
                    skipWs();
                    if (src[pos] === ')') pos++;
                    return v;
                }
                if (src[pos] === '"' || src[pos] === "'") {
                    const q = src[pos++];
                    let out = '';
                    while (pos < src.length && src[pos] !== q) {
                        if (src[pos] === '\\' && pos + 1 < src.length) pos++;
                        out += src[pos++];
                    }
                    if (src[pos] === q) pos++;
                    return out;
                }
                const mNum = src.slice(pos).match(/^-?\d+(?:\.\d+)?/);
                if (mNum) {
                    pos += mNum[0].length;
                    return Number(mNum[0]);
                }
                const mId = src.slice(pos).match(/^[a-zA-Z_][a-zA-Z0-9_]*/);
                if (mId) {
                    pos += mId[0].length;
                    if (mId[0] === 'true') return 1;
                    if (mId[0] === 'false' || mId[0] === 'null' || mId[0] === 'undefined') return 0;
                    return mId[0];
                }
                return 0;
            }
            function parseUnary() {
                const rest = peek();
                if (rest.startsWith('!')) { pos++; return isCbsTruthy(parseUnary()) ? 0 : 1; }
                if (rest.startsWith('-') && !/^-\d/.test(rest)) { pos++; return -Number(parseUnary() || 0); }
                return parsePrimary();
            }
            function parseMul() {
                let left = parseUnary();
                while (true) {
                    const rest = peek();
                    const op = rest[0];
                    if (op !== '*' && op !== '/' && op !== '%') break;
                    pos++;
                    const right = Number(parseUnary() || 0);
                    const l = Number(left || 0);
                    left = op === '*' ? l * right : op === '/' ? (right === 0 ? 0 : l / right) : (right === 0 ? 0 : l % right);
                }
                return left;
            }
            function parseAdd() {
                let left = parseMul();
                while (true) {
                    const rest = peek();
                    const op = rest[0];
                    if (op !== '+' && op !== '-') break;
                    pos++;
                    const right = parseMul();
                    if (op === '+' && (typeof left === 'string' || typeof right === 'string')) left = String(left) + String(right);
                    else left = op === '+' ? Number(left || 0) + Number(right || 0) : Number(left || 0) - Number(right || 0);
                }
                return left;
            }
            function parseCmp() {
                let left = parseAdd();
                while (true) {
                    const rest = peek();
                    const m = rest.match(/^(===|!==|==|!=|>=|<=|=|>|<)/);
                    if (!m) break;
                    pos += m[1].length;
                    const right = parseAdd();
                    const op = m[1];
                    const bothNum = (typeof left === 'number' || (typeof left === 'string' && left.trim() !== '' && Number.isFinite(Number(left))))
                        && (typeof right === 'number' || (typeof right === 'string' && right.trim() !== '' && Number.isFinite(Number(right))));
                    if (op === '=' || op === '==' || op === '===') left = (String(left) === String(right) || (bothNum && Number(left) === Number(right))) ? 1 : 0;
                    else if (op === '!=' || op === '!==') left = (String(left) !== String(right) && !(bothNum && Number(left) === Number(right))) ? 1 : 0;
                    else if (op === '>') left = Number(left) > Number(right) ? 1 : 0;
                    else if (op === '<') left = Number(left) < Number(right) ? 1 : 0;
                    else if (op === '>=') left = Number(left) >= Number(right) ? 1 : 0;
                    else if (op === '<=') left = Number(left) <= Number(right) ? 1 : 0;
                }
                return left;
            }
            function parseAnd() {
                let left = parseCmp();
                while (peek().startsWith('&&')) {
                    pos += 2;
                    const right = parseCmp();
                    left = isCbsTruthy(left) && isCbsTruthy(right) ? 1 : 0;
                }
                return left;
            }
            function parseOr() {
                let left = parseAnd();
                while (peek().startsWith('||')) {
                    pos += 2;
                    const right = parseAnd();
                    left = isCbsTruthy(left) || isCbsTruthy(right) ? 1 : 0;
                }
                return left;
            }
            try {
                const res = parseOr();
                return typeof res === 'number' && !Number.isFinite(res) ? '0' : String(res);
            } catch (_) {
                return '0';
            }
        }

        function evalWhenCondition(rawCond, ctx, depth) {
            const tokens = splitTopLevel(String(rawCond || ''), '::').map((t) => t.trim());
            while (tokens.length && (tokens[0] === 'keep' || tokens[0] === 'legacy')) {
                tokens.shift();
            }
            if (!tokens.length) return false;

            const evalWhenCmp = (leftRaw, op, rightRaw) => {
                const lStr = String(leftRaw ?? '');
                const rStr = String(rightRaw ?? '');
                if (op === 'is' || op === '==' || op === '=') return lStr === rStr;
                if (op === 'isnot' || op === '!=') return lStr !== rStr;
                if (op === '>' || op === 'greater') return Number(lStr) > Number(rStr);
                if (op === '<' || op === 'less') return Number(lStr) < Number(rStr);
                if (op === '>=' || op === 'greater_equal' || op === 'greaterequal') return Number(lStr) >= Number(rStr);
                if (op === '<=' || op === 'less_equal' || op === 'lessequal') return Number(lStr) <= Number(rStr);
                if (op === 'includes' || op === 'contains') {
                    if (lStr.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(lStr);
                            if (Array.isArray(arr)) return arr.some((x) => String(x) === rStr);
                        } catch (_) {}
                    }
                    return lStr.includes(rStr);
                }
                if (op === 'in' || op === 'notin') {
                    let found = false;
                    if (rStr.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(rStr);
                            if (Array.isArray(arr)) found = arr.some((x) => String(x) === lStr);
                        } catch (_) {}
                    } else {
                        found = rStr.split(',').map((s) => s.trim()).includes(lStr);
                    }
                    return op === 'in' ? found : !found;
                }
                return false;
            };

            const CMP_OPS = new Set([
                'is', 'isnot', 'vis', 'visnot', 'tis', 'tisnot',
                '==', '=', '!=', '>', 'greater', '<', 'less',
                '>=', 'greater_equal', 'greaterequal', '<=', 'less_equal', 'lessequal',
                'in', 'notin', 'includes', 'contains',
            ]);

            const evalAtom = (arr) => {
                if (!arr.length) return false;
                let neg = false;
                let idx = 0;
                while (idx < arr.length && arr[idx] === 'not') {
                    neg = !neg;
                    idx += 1;
                }
                const rem = arr.slice(idx);
                let result = false;
                if (rem.length === 1 && (rem[0] === 'is_first_msg' || rem[0] === 'isfirstmsg')) {
                    result = ctx.chatIndex === -1 || ctx.chatIndex === 0;
                } else if (rem.length === 1 && (rem[0] === 'is_last_msg' || rem[0] === 'islastmsg')) {
                    result = ctx.chatIndex === ctx.lastMessageId;
                } else if (rem.length >= 3 && CMP_OPS.has(rem[1])) {
                    const op = rem[1];
                    const right = evalCBS(rem.slice(2).join('::'), ctx, depth + 1).trim();
                    if (op === 'vis' || op === 'visnot') {
                        const varKey = evalCBS(rem[0], ctx, depth + 1).trim();
                        const val = Object.prototype.hasOwnProperty.call(ctx.vars, varKey) ? String(ctx.vars[varKey] ?? '') : '';
                        result = op === 'vis' ? (val === right) : (val !== right);
                    } else if (op === 'tis' || op === 'tisnot') {
                        const togKey = evalCBS(rem[0], ctx, depth + 1).trim();
                        const val = Object.prototype.hasOwnProperty.call(ctx.globalVars, 'toggle_' + togKey)
                            ? String(ctx.globalVars['toggle_' + togKey] ?? '')
                            : (Object.prototype.hasOwnProperty.call(ctx.globalVars, togKey) ? String(ctx.globalVars[togKey] ?? '') : '');
                        result = op === 'tis' ? (val === right) : (val !== right);
                    } else {
                        const left = evalCBS(rem[0], ctx, depth + 1).trim();
                        result = evalWhenCmp(left, op, right);
                    }
                } else if (rem.length >= 2 && (rem[0] === 'var' || rem[0] === 'toggle')) {
                    const k = evalCBS(rem[1], ctx, depth + 1).trim();
                    const rawVal = rem[0] === 'var'
                        ? (Object.prototype.hasOwnProperty.call(ctx.vars, k) ? ctx.vars[k] : 'null')
                        : (Object.prototype.hasOwnProperty.call(ctx.globalVars, k)
                            ? ctx.globalVars[k]
                            : ctx.globalVars['toggle_' + k]);
                    if (rem.length >= 4 && CMP_OPS.has(rem[2])) {
                        const r = evalCBS(rem.slice(3).join('::'), ctx, depth + 1).trim();
                        result = evalWhenCmp(String(rawVal ?? ''), rem[2], r);
                    } else {
                        result = isCbsTruthy(rawVal);
                    }
                } else {
                    const val = evalCBS(rem.join('::'), ctx, depth + 1).trim();
                    result = isCbsTruthy(val);
                }
                return neg ? !result : result;
            };

            // Split by ::or:: (lowest precedence) then ::and::
            const orGroups = [];
            let curOr = [];
            for (const tok of tokens) {
                if (tok === 'or') {
                    orGroups.push(curOr);
                    curOr = [];
                } else {
                    curOr.push(tok);
                }
            }
            orGroups.push(curOr);

            for (const og of orGroups) {
                const andAtoms = [];
                let curAnd = [];
                for (const tok of og) {
                    if (tok === 'and') {
                        andAtoms.push(curAnd);
                        curAnd = [];
                    } else {
                        curAnd.push(tok);
                    }
                }
                andAtoms.push(curAnd);
                if (andAtoms.length && andAtoms.every((a) => evalAtom(a))) {
                    return true;
                }
            }
            return false;
        }

        function findBlockBranches(str, startAfterOpen, ignoreElse = false) {
            const branches = [];
            let blockDepth = 1;
            let segStart = startAfterOpen;
            let curCond = null; // first segment condition is handled by caller
            let pos = startAfterOpen;
            while (pos < str.length) {
                const openAt = str.indexOf('{{', pos);
                if (openAt < 0) break;
                const closeAt = findMatchingClose(str, openAt);
                if (closeAt < 0) break;
                const inner = str.slice(openAt + 2, closeAt);
                const trimmed = inner.trim();

                if (/^#(?:when|if|if_pure|each|func|escape)(?:[\s:]|$)/i.test(trimmed)) {
                    blockDepth += 1;
                } else if (trimmed.startsWith('/') && !trimmed.startsWith('//')) {
                    blockDepth -= 1;
                    if (blockDepth === 0) {
                        branches.push({ cond: curCond, body: str.slice(segStart, openAt) });
                        return { branches, endPos: closeAt + 2 };
                    }
                } else if (!ignoreElse && blockDepth === 1 && /^:(?:else|elif|elseif|else\s+if)(?:[\s:]|$)/i.test(trimmed)) {
                    branches.push({ cond: curCond, body: str.slice(segStart, openAt) });
                    if (/^:else\s*$/i.test(trimmed)) {
                        curCond = '__ELSE__';
                    } else {
                        curCond = trimmed.replace(/^:(?:elif|elseif|else\s+if)(?:::|\s+)/i, '');
                    }
                    segStart = closeAt + 2;
                }
                pos = closeAt + 2;
            }
            return null;
        }

        function parseEachHeader(argStr) {
            const topParts = splitTopLevel(argStr, '::');
            if (topParts.length >= 2) {
                return {
                    iterExpr: topParts.slice(0, -1).join('::').trim(),
                    slotName: topParts[topParts.length - 1].trim(),
                };
            }
            let depth = 0;
            let lastWsStart = -1;
            let lastWsEnd = -1;
            let i = 0;
            while (i < argStr.length) {
                if (argStr[i] === '{' && argStr[i + 1] === '{') {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if (argStr[i] === '}' && argStr[i + 1] === '}') {
                    depth = Math.max(0, depth - 1);
                    i += 2;
                    continue;
                }
                if (depth === 0 && /\s/.test(argStr[i])) {
                    const start = i;
                    while (i < argStr.length && /\s/.test(argStr[i])) i += 1;
                    if (i < argStr.length) {
                        lastWsStart = start;
                        lastWsEnd = i;
                    }
                    continue;
                }
                i += 1;
            }
            if (lastWsStart >= 0) {
                return {
                    iterExpr: argStr.slice(0, lastWsStart).trim(),
                    slotName: argStr.slice(lastWsEnd).trim(),
                };
            }
            return { iterExpr: argStr.trim(), slotName: '' };
        }

        function getModuleAssetListJson(ns, ctx) {
            const nsLower = String(ns || '').trim().toLowerCase();
            const mods = Array.isArray(ctx && ctx.enabledModules) ? ctx.enabledModules : [];
            let matched = mods.filter((m) => {
                if (!m) return false;
                if (!nsLower) return true;
                return String(m.namespace || '').trim().toLowerCase() === nsLower;
            });
            if (!matched.length && nsLower) {
                matched = mods.filter((m) => m && (
                    String(m.id || '').trim().toLowerCase() === nsLower ||
                    String(m.name || '').trim().toLowerCase() === nsLower
                ));
            }
            const out = [];
            const seen = new Set();
            for (const m of matched) {
                if (!Array.isArray(m.assets)) continue;
                for (const a of m.assets) {
                    if (!Array.isArray(a) || !a[0]) continue;
                    const name = String(a[0]);
                    if (!seen.has(name)) {
                        seen.add(name);
                        out.push(name);
                    }
                    if (a[2] && !name.includes('.')) {
                        const withExt = `${name}.${String(a[2])}`;
                        if (!seen.has(withExt)) {
                            seen.add(withExt);
                            out.push(withExt);
                        }
                    }
                }
            }
            return JSON.stringify(out);
        }

        function evalCBS(input, ctx, depth = 0) {
            const str = String(input ?? '');
            if (!str || depth > 200 || !str.includes('{{')) return str;

            let out = '';
            let pos = 0;
            while (pos < str.length) {
                const openAt = str.indexOf('{{', pos);
                if (openAt < 0) {
                    out += str.slice(pos);
                    break;
                }
                out += str.slice(pos, openAt);
                const closeAt = findMatchingClose(str, openAt);
                if (closeAt < 0) {
                    out += str.slice(openAt);
                    break;
                }
                const rawInner = str.slice(openAt + 2, closeAt);
                const trimmed = rawInner.trim();

                // Raw escape block: {{#escape}}...{{/escape}}
                if (/^#escape(?:[\s:]|$)/i.test(trimmed)) {
                    const parsed = findBlockBranches(str, closeAt + 2, true);
                    if (parsed) {
                        out += parsed.branches.length ? parsed.branches[0].body : '';
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Pure display block: {{#pure_display}}...{{/pure_display}} / {{#pure}}...{{/pure}}
                if (/^#pure(?:_?display)?(?:[\s:]|$)/i.test(trimmed)) {
                    const parsed = findBlockBranches(str, closeAt + 2, true);
                    if (parsed) {
                        out += evalCBS(parsed.branches.length ? parsed.branches[0].body : '', ctx, depth + 1);
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Block conditionals: {{#when...}}, {{#if...}}, {{#if_pure...}}
                const blockMatch = trimmed.match(/^#(when|if_pure|if)(?:::|\s+)([\s\S]*)$/i);
                if (blockMatch) {
                    const parsed = findBlockBranches(str, closeAt + 2);
                    if (parsed) {
                        const firstCond = blockMatch[2];
                        let chosenBody = '';
                        for (let bi = 0; bi < parsed.branches.length; bi++) {
                            const br = parsed.branches[bi];
                            const condStr = bi === 0 ? firstCond : br.cond;
                            if (condStr === '__ELSE__' || evalWhenCondition(condStr, ctx, depth)) {
                                chosenBody = br.body;
                                break;
                            }
                        }
                        if (chosenBody) {
                            let bodyToRender = chosenBody;
                            if (bodyToRender.startsWith('\r\n')) bodyToRender = bodyToRender.slice(2);
                            else if (bodyToRender.startsWith('\n')) bodyToRender = bodyToRender.slice(1);
                            out += evalCBS(bodyToRender, ctx, depth + 1);
                        }
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Loop block: {{#each arrayExpr slotName}}...{{/each}}
                const eachMatch = trimmed.match(/^#each(?:::|\s+)([\s\S]*)$/i);
                if (eachMatch) {
                    const parsed = findBlockBranches(str, closeAt + 2);
                    if (parsed) {
                        const { iterExpr, slotName } = parseEachHeader(eachMatch[1]);
                        const rawList = evalCBS(iterExpr, ctx, depth + 1).trim();
                        let arr = [];
                        if (rawList.startsWith('[')) {
                            try {
                                const parsedArr = JSON.parse(rawList);
                                if (Array.isArray(parsedArr)) arr = parsedArr;
                            } catch (_) {}
                        }
                        if (!arr.length && rawList && !rawList.startsWith('[')) {
                            arr = rawList.split('::').filter(Boolean);
                        }
                        let bodyToRender = parsed.branches.length ? parsed.branches[0].body : '';
                        if (bodyToRender.startsWith('\r\n')) bodyToRender = bodyToRender.slice(2);
                        else if (bodyToRender.startsWith('\n')) bodyToRender = bodyToRender.slice(1);

                        const slots = ctx.slots || (ctx.slots = Object.create(null));
                        const hadPrev = slotName && Object.prototype.hasOwnProperty.call(slots, slotName);
                        const prevVal = hadPrev ? slots[slotName] : undefined;
                        const limit = Math.min(arr.length, 20000);
                        for (let i = 0; i < limit; i++) {
                            if (slotName) slots[slotName] = String(arr[i] ?? '');
                            const iterOut = evalCBS(bodyToRender, ctx, depth + 1);
                            if (/\S/.test(iterOut)) out += iterOut;
                        }
                        if (slotName) {
                            if (hadPrev) slots[slotName] = prevVal;
                            else delete slots[slotName];
                        }
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Define inline CBS function {{#func name [args...]}}...{{/func}}
                const funcMatch = trimmed.match(/^#func(?:(?:::|\s+)([\s\S]*))?$/i);
                if (funcMatch) {
                    const parsed = findBlockBranches(str, closeAt + 2, true);
                    if (parsed) {
                        const headerTokens = String(funcMatch[1] || '').split(/(?:\s+|::)/).map((t) => t.trim()).filter(Boolean);
                        const funcName = headerTokens[0] || '';
                        if (funcName) {
                            if (!ctx.functions) ctx.functions = new Map();
                            ctx.functions.set(funcName, {
                                data: (parsed.branches[0] ? parsed.branches[0].body : '').trim(),
                                params: headerTokens.slice(1),
                            });
                        }
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Preserve asset/inlay macros for inline resolution (resolve nested CBS inside arguments)
                const assetMacro = rawInner.match(/^\s*(img|raw|path|asset|image|emotion|inlay|inlayed)::([\s\S]+)$/i);
                if (assetMacro) {
                    const resolvedArg = evalCBS(assetMacro[2], ctx, depth + 1).trim();
                    out += `{{${assetMacro[1].toLowerCase()}::${resolvedArg}}}`;
                    pos = closeAt + 2;
                    continue;
                }

                // Expression {{? ...}}
                if (trimmed.startsWith('?')) {
                    const exprStr = evalCBS(trimmed.slice(1), ctx, depth + 1);
                    out += evalSimpleExpr(exprStr);
                    pos = closeAt + 2;
                    continue;
                }

                let parts = splitTopLevel(rawInner, '::');
                let cmd = (parts[0] || '').trim().toLowerCase();
                if (parts.length === 1 && cmd.includes(':')) {
                    const colonIdx = rawInner.indexOf(':');
                    cmd = rawInner.slice(0, colonIdx).trim().toLowerCase();
                    parts = [cmd, rawInner.slice(colonIdx + 1)];
                }
                const effectiveParts = parts;

                if (cmd === 'user') {
                    out += ctx.userName || 'User';
                } else if (cmd === 'char') {
                    out += ctx.charName || 'Character';
                } else if (cmd === 'persona') {
                    out += ctx.personaPrompt || '';
                } else if (cmd === 'description' || cmd === 'char_desc') {
                    out += ctx.charDesc || '';
                } else if (cmd === 'personality') {
                    out += ctx.personality || '';
                } else if (cmd === 'scenario') {
                    out += ctx.scenario || '';
                } else if (cmd === 'authorsnote' || cmd === 'authornote') {
                    out += ctx.note || '';
                } else if (cmd === 'globalnote') {
                    out += ctx.globalNote || '';
                } else if (cmd === 'mainprompt') {
                    out += ctx.mainPrompt || '';
                } else if (cmd === 'jailbreak') {
                    out += ctx.jailbreak || '';
                } else if (cmd === 'source') {
                    const target = evalCBS(effectiveParts[1] || '', ctx, depth + 1).trim().toLowerCase();
                    const rawSrc = target === 'user' ? String(ctx.userIcon || '') : (target === 'char' ? String(ctx.charImage || '') : '');
                    if (rawSrc) {
                        out += /^(?:https?:\/\/|data:image\/|\/)/i.test(rawSrc) ? rawSrc : `{{raw::${rawSrc}}}`;
                    }
                } else if (cmd === 'lastmessage') {
                    const list = Array.isArray(ctx.chatList) ? ctx.chatList : [];
                    if (list.length) out += String((list[list.length - 1] && list[list.length - 1].content) ?? '');
                } else if (cmd === 'lastcharmessage') {
                    const list = Array.isArray(ctx.chatList) ? ctx.chatList : [];
                    for (let li = list.length - 1; li >= 0; li -= 1) {
                        if (list[li] && list[li].role !== 'user') { out += String(list[li].content ?? ''); break; }
                    }
                } else if (cmd === 'lastusermessage') {
                    const list = Array.isArray(ctx.chatList) ? ctx.chatList : [];
                    for (let li = list.length - 1; li >= 0; li -= 1) {
                        if (list[li] && list[li].role === 'user') { out += String(list[li].content ?? ''); break; }
                    }
                } else if (cmd === 'firstmessage') {
                    out += String(ctx.firstMessage || '');
                } else if (cmd === 'idle_duration' || cmd === 'idleduration') {
                    out += String(ctx.idleDuration || '0s');
                } else if (cmd === 'role') {
                    out += ctx.msgRole || 'char';
                } else if (cmd === 'br' || cmd === 'newline') {
                    out += '\n';
                } else if (cmd === 'blank' || cmd === 'comment' || cmd === 'hidden_key' || cmd === 'hiddenkey' || cmd.startsWith('//')) {
                    // hidden / non-prose
                } else if (cmd === 'chat_index' || cmd === 'chatindex' || cmd === 'chat_id') {
                    out += String(ctx.chatIndex ?? 0);
                } else if (cmd === 'lastmessageid' || cmd === 'last_message_id') {
                    out += String(ctx.lastMessageId ?? 0);
                } else if (cmd === 'message_count' || cmd === 'msgcount') {
                    out += String(Array.isArray(ctx.chatList) ? ctx.chatList.length : Math.max(0, (ctx.lastMessageId ?? -1) + 1));
                } else if (cmd === 'is_first_msg' || cmd === 'isfirstmsg') {
                    out += (ctx.chatIndex === -1 || ctx.chatIndex === 0) ? '1' : '0';
                } else if (cmd === 'is_last_msg' || cmd === 'islastmsg') {
                    out += (ctx.chatIndex === ctx.lastMessageId) ? '1' : '0';
                } else if (cmd === 'previous_chat_log' || cmd === 'previouschatlog') {
                    const idx = Number(evalCBS(effectiveParts[1] || '', ctx, depth + 1).trim());
                    if (Array.isArray(ctx.chatList) && Number.isInteger(idx) && idx >= 0 && idx < ctx.chatList.length) {
                        out += String((ctx.chatList[idx] && ctx.chatList[idx].content) ?? '');
                    }
                } else if (cmd === 'history' || cmd === 'raw_history') {
                    const sub = evalCBS(effectiveParts[1] || '', ctx, depth + 1).trim().toLowerCase();
                    const list = Array.isArray(ctx.chatList) ? ctx.chatList : [];
                    if (sub === 'role') {
                        out += JSON.stringify(list.map((m) => `${m && m.role === 'user' ? 'user' : 'char'}: ${String((m && m.content) ?? '')}`));
                    } else {
                        out += JSON.stringify(list.map((m) => String((m && m.content) ?? '')));
                    }
                } else if (cmd === 'array' || cmd === 'makearray' || cmd === 'a') {
                    out += JSON.stringify(effectiveParts.slice(1).map((p) => evalCBS(p, ctx, depth + 1)));
                } else if (cmd === 'length') {
                    const valStr = evalCBS(effectiveParts[1] || '', ctx, depth + 1);
                    const tr = valStr.trim();
                    let lenOut = null;
                    if (tr.startsWith('[')) {
                        try {
                            const parsed = JSON.parse(tr);
                            if (Array.isArray(parsed)) lenOut = String(parsed.length);
                        } catch (_) {}
                    }
                    out += lenOut !== null ? lenOut : String(valStr.length);
                } else if (cmd === 'contains') {
                    const hay = evalCBS(effectiveParts[1] || '', ctx, depth + 1);
                    const needle = evalCBS(effectiveParts[2] || '', ctx, depth + 1);
                    out += hay.includes(needle) ? '1' : '0';
                } else if (cmd === 'replace') {
                    const srcText = evalCBS(effectiveParts[1] || '', ctx, depth + 1);
                    const fromStr = evalCBS(effectiveParts[2] || '', ctx, depth + 1);
                    const toStr = evalCBS(effectiveParts[3] || '', ctx, depth + 1);
                    out += srcText.split(fromStr).join(toStr);
                } else if (cmd === 'ruby') {
                    const baseTxt = evalCBS(effectiveParts[1] || '', ctx, depth + 1);
                    const rtTxt = evalCBS(effectiveParts[2] || '', ctx, depth + 1);
                    out += `<ruby>${baseTxt}<rt>${rtTxt}</rt></ruby>`;
                } else if (cmd === 'random') {
                    let choices = effectiveParts.slice(1).map((p) => evalCBS(p, ctx, depth + 1));
                    if (choices.length === 1) {
                        if (choices[0].includes(':')) choices = choices[0].split(':');
                        else if (choices[0].includes(',')) choices = choices[0].split(',');
                    }
                    if (choices.length) out += String(choices[Math.floor(Math.random() * choices.length)] ?? '');
                } else if (cmd === 'roll') {
                    const spec = evalCBS(effectiveParts[1] || '20', ctx, depth + 1).trim();
                    const dm = spec.match(/^(\d+)d(\d+)$/i);
                    if (dm) {
                        const cnt = Math.min(100, Math.max(1, Number(dm[1]) || 1));
                        const sides = Math.max(1, Number(dm[2]) || 20);
                        let total = 0;
                        for (let ri = 0; ri < cnt; ri += 1) total += 1 + Math.floor(Math.random() * sides);
                        out += String(total);
                    } else {
                        const sides = Math.max(1, Number(spec) || 20);
                        out += String(1 + Math.floor(Math.random() * sides));
                    }
                } else if (cmd === 'u' || cmd === 'unicode') {
                    const cp = parseInt(evalCBS(effectiveParts[1] || '', ctx, depth + 1).trim(), 16);
                    if (Number.isFinite(cp) && cp >= 0 && cp <= 0x10FFFF) out += String.fromCodePoint(cp);
                } else if (cmd === 'time' || cmd === 'date' || cmd === 'isodate' || cmd === 'isotime' || cmd === 'unixtime') {
                    const d = new Date();
                    if (cmd === 'unixtime') {
                        out += String(Math.floor(d.getTime() / 1000));
                    } else if (cmd === 'isodate') {
                        out += d.toISOString().slice(0, 10);
                    } else if (cmd === 'isotime') {
                        out += d.toISOString().slice(11, 19);
                    } else {
                        const pad = (n) => String(n).padStart(2, '0');
                        const defFmt = cmd === 'date' ? 'YYYY-MM-DD' : 'HH:mm:ss';
                        const fmt = evalCBS(effectiveParts[1] || defFmt, ctx, depth + 1).trim() || defFmt;
                        const tMap = { YYYY: String(d.getFullYear()), YY: String(d.getFullYear()).slice(-2), MM: pad(d.getMonth() + 1), DD: pad(d.getDate()), HH: pad(d.getHours()), mm: pad(d.getMinutes()), ss: pad(d.getSeconds()) };
                        out += fmt.replace(/YYYY|YY|MM|DD|HH|mm|ss/g, (tk) => tMap[tk] ?? tk);
                    }
                } else if (cmd === 'slot') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const slots = ctx.slots || {};
                    if (k && Object.prototype.hasOwnProperty.call(slots, k)) {
                        out += String(slots[k]);
                    } else if (!k) {
                        const first = Object.values(slots)[0];
                        out += first !== undefined ? String(first) : '';
                    }
                } else if (cmd === 'module_assetlist' || cmd === 'moduleassetlist') {
                    const ns = evalCBS(parts.slice(1).join('::'), ctx, depth + 1);
                    out += getModuleAssetListJson(ns, ctx);
                } else if (cmd === 'assetlist' || cmd === 'char_assetlist') {
                    const list = Array.isArray(ctx && ctx.charAssetNames) ? ctx.charAssetNames : [];
                    out += JSON.stringify(list);
                } else if (cmd === 'emotionlist') {
                    const list = Array.isArray(ctx && ctx.emotionNames) ? ctx.emotionNames : [];
                    out += JSON.stringify(list);
                } else if (cmd === 'button') {
                    const lbl = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const trig = evalCBS(parts[2] || '', ctx, depth + 1).trim();
                    if (trig) {
                        out += `<button type="button" class="risu-cbs-btn" risu-trigger="${escapeHtml(trig)}">${escapeHtml(lbl || trig)}</button>`;
                    }
                } else if (cmd === 'getvar' || cmd === 'getchatvar' || cmd === 'var') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    out += Object.prototype.hasOwnProperty.call(ctx.vars, k) ? String(ctx.vars[k]) : 'null';
                } else if (cmd === 'setvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const v = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    if (k) ctx.vars[k] = v;
                } else if (cmd === 'setdefaultvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const v = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    if (k && (!Object.prototype.hasOwnProperty.call(ctx.vars, k) || ctx.vars[k] === 'null' || ctx.vars[k] === '')) {
                        ctx.vars[k] = v;
                    }
                } else if (cmd === 'addvar' || cmd === 'subvar' || cmd === 'mulvar' || cmd === 'divvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const operand = Number(evalCBS(parts[2] || '0', ctx, depth + 1)) || 0;
                    const curNum = Number(ctx.vars[k]) || 0;
                    if (k) {
                        if (cmd === 'addvar') ctx.vars[k] = String(curNum + operand);
                        else if (cmd === 'subvar') ctx.vars[k] = String(curNum - operand);
                        else if (cmd === 'mulvar') ctx.vars[k] = String(curNum * operand);
                        else ctx.vars[k] = operand === 0 ? '0' : String(curNum / operand);
                    }
                } else if (cmd === 'gettempvar' || cmd === 'tempvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    out += Object.prototype.hasOwnProperty.call(ctx.tempVars, k) ? String(ctx.tempVars[k]) : '';
                } else if (cmd === 'settempvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const v = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    if (k) ctx.tempVars[k] = v;
                } else if (cmd === 'getglobalvar' || cmd === 'globalvar' || cmd === 'toggle') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    if (Object.prototype.hasOwnProperty.call(ctx.globalVars, k)) out += String(ctx.globalVars[k]);
                    else if (Object.prototype.hasOwnProperty.call(ctx.globalVars, 'toggle_' + k)) out += String(ctx.globalVars['toggle_' + k]);
                    else out += 'null';
                } else if (cmd === 'equal' || cmd === 'eq' || cmd === '==') {
                    const a = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const b = evalCBS(parts[2] || '', ctx, depth + 1).trim();
                    const na = Number(a);
                    const nb = Number(b);
                    out += (a === b || (cmd !== 'equal' && a !== '' && b !== '' && Number.isFinite(na) && Number.isFinite(nb) && na === nb)) ? '1' : '0';
                } else if (cmd === 'not_equal' || cmd === 'notequal' || cmd === 'neq' || cmd === '!=') {
                    const a = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const b = evalCBS(parts[2] || '', ctx, depth + 1).trim();
                    const na = Number(a);
                    const nb = Number(b);
                    out += (a !== b && !(cmd !== 'not_equal' && cmd !== 'notequal' && a !== '' && b !== '' && Number.isFinite(na) && Number.isFinite(nb) && na === nb)) ? '1' : '0';
                } else if (cmd === 'greater' || cmd === 'gt' || cmd === 'greaterthan' || cmd === 'greater_than' || cmd === '>') {
                    const a = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    const b = Number(evalCBS(parts[2] || '', ctx, depth + 1).trim());
                    out += a > b ? '1' : '0';
                } else if (cmd === 'less' || cmd === 'lt' || cmd === 'lessthan' || cmd === 'less_than' || cmd === '<') {
                    const a = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    const b = Number(evalCBS(parts[2] || '', ctx, depth + 1).trim());
                    out += a < b ? '1' : '0';
                } else if (cmd === 'greater_equal' || cmd === 'greaterequal' || cmd === 'gte' || cmd === 'greaterthanequal' || cmd === 'greater_than_equal' || cmd === '>=') {
                    const a = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    const b = Number(evalCBS(parts[2] || '', ctx, depth + 1).trim());
                    out += a >= b ? '1' : '0';
                } else if (cmd === 'less_equal' || cmd === 'lessequal' || cmd === 'lte' || cmd === 'lessthanequal' || cmd === 'less_than_equal' || cmd === '<=') {
                    const a = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    const b = Number(evalCBS(parts[2] || '', ctx, depth + 1).trim());
                    out += a <= b ? '1' : '0';
                } else if (cmd === 'tonumber') {
                    const n = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    out += Number.isFinite(n) ? String(n) : '0';
                } else if (cmd === 'return') {
                    out += evalCBS(parts[1] || '', ctx, depth + 1);
                } else if (cmd === 'and' || cmd === 'all') {
                    const vals = parts.slice(1).map((p) => evalCBS(p, ctx, depth + 1));
                    out += vals.length && vals.every((v) => isCbsTruthy(v)) ? '1' : '0';
                } else if (cmd === 'or' || cmd === 'any') {
                    const vals = parts.slice(1).map((p) => evalCBS(p, ctx, depth + 1));
                    out += vals.some((v) => isCbsTruthy(v)) ? '1' : '0';
                } else if (cmd === 'not') {
                    out += isCbsTruthy(evalCBS(parts[1] || '', ctx, depth + 1)) ? '0' : '1';
                } else if (cmd === 'abs') {
                    const v = Number(evalCBS(parts.slice(1).join('::'), ctx, depth + 1).trim()) || 0;
                    out += String(Math.abs(v));
                } else if (cmd === 'sum') {
                    let s = 0;
                    for (const p of parts.slice(1)) {
                        s += Number(evalCBS(p, ctx, depth + 1).trim()) || 0;
                    }
                    out += String(s);
                } else if (cmd === 'calc') {
                    out += evalSimpleExpr(evalCBS(parts.slice(1).join('::'), ctx, depth + 1));
                } else if (cmd === 'trim') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).trim();
                } else if (cmd === 'lower' || cmd === 'lowercase') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).toLowerCase();
                } else if (cmd === 'upper' || cmd === 'uppercase') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).toUpperCase();
                } else if (cmd === 'includes') {
                    const hay = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const needle = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    let found = hay.includes(needle);
                    if (!found && hay.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(hay);
                            if (Array.isArray(arr)) found = arr.some((item) => String(item) === needle);
                        } catch {}
                    }
                    out += found ? '1' : '0';
                } else if (cmd === 'startswith') {
                    const hay = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const prefix = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    out += hay.startsWith(prefix) ? '1' : '0';
                } else if (cmd === 'endswith') {
                    const hay = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const suffix = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    out += hay.endsWith(suffix) ? '1' : '0';
                } else if (cmd === 'index_of' || cmd === 'indexof') {
                    const hay = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const needle = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    let idx = -1;
                    if (hay.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(hay);
                            if (Array.isArray(arr)) idx = arr.findIndex((item) => String(item) === needle);
                        } catch {}
                    }
                    if (idx < 0 && !hay.trim().startsWith('[')) idx = hay.indexOf(needle);
                    out += String(idx);
                } else if (cmd === 'split') {
                    const src = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const sep = parts.length > 2 ? evalCBS(parts.slice(2).join('::'), ctx, depth + 1) : ',';
                    out += JSON.stringify(src.split(sep));
                } else if (cmd === 'join') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const sep = parts.length > 2 ? evalCBS(parts.slice(2).join('::'), ctx, depth + 1) : ',';
                    let items = [];
                    if (rawArr.startsWith('[')) {
                        try {
                            const parsed = JSON.parse(rawArr);
                            if (Array.isArray(parsed)) items = parsed.map((v) => String(v ?? ''));
                        } catch {}
                    } else if (rawArr) {
                        items = rawArr.split('§');
                    }
                    out += items.join(sep);
                } else if (cmd === 'array_element' || cmd === 'arrayelement') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const idx = Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1)));
                    let items = null;
                    if (rawArr.startsWith('[')) {
                        try {
                            const parsed = JSON.parse(rawArr);
                            if (Array.isArray(parsed)) items = parsed;
                        } catch {}
                    }
                    if (items && Number.isInteger(idx)) {
                        const resolvedIdx = idx < 0 ? items.length + idx : idx;
                        if (resolvedIdx >= 0 && resolvedIdx < items.length) {
                            const v = items[resolvedIdx];
                            out += typeof v === 'object' && v !== null ? JSON.stringify(v) : String(v ?? '');
                        }
                    }
                } else if (cmd === 'array_length' || cmd === 'arraylength') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    let len = 0;
                    if (rawArr.startsWith('[')) {
                        try {
                            const parsed = JSON.parse(rawArr);
                            if (Array.isArray(parsed)) len = parsed.length;
                        } catch {}
                    }
                    out += String(len);
                } else if (cmd === 'round' || cmd === 'floor' || cmd === 'ceil') {
                    const n = Number(evalCBS(parts[1] ?? '0', ctx, depth + 1).trim()) || 0;
                    out += String(cmd === 'round' ? Math.round(n) : (cmd === 'floor' ? Math.floor(n) : Math.ceil(n)));
                } else if (cmd === 'min' || cmd === 'max') {
                    const nums = parts.slice(1).map((p) => Number(evalCBS(p, ctx, depth + 1).trim())).filter((n) => Number.isFinite(n));
                    out += nums.length ? String(cmd === 'min' ? Math.min(...nums) : Math.max(...nums)) : '0';
                } else if (cmd === 'rem' || cmd === 'mod') {
                    const a = Number(evalCBS(parts[1] ?? '0', ctx, depth + 1).trim()) || 0;
                    const b = Number(evalCBS(parts[2] ?? '1', ctx, depth + 1).trim()) || 0;
                    out += b === 0 ? '0' : String(a % b);
                } else if (cmd === 'fixnum' || cmd === 'tofixed') {
                    const n = Number(evalCBS(parts[1] ?? '0', ctx, depth + 1).trim()) || 0;
                    const dec = Math.max(0, Math.min(20, Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0)));
                    out += n.toFixed(dec);
                } else if (cmd === 'substr' || cmd === 'substring' || cmd === 'slice') {
                    const s = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const start = Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0);
                    if (parts.length > 3) {
                        const end = Math.trunc(Number(evalCBS(parts[3] ?? '0', ctx, depth + 1).trim()) || 0);
                        out += cmd === 'slice' ? s.slice(start, end) : s.substring(start, end);
                    } else {
                        out += cmd === 'slice' ? s.slice(start) : s.substring(start);
                    }
                } else if (cmd === 'capitalize') {
                    const s = evalCBS(parts.slice(1).join('::'), ctx, depth + 1);
                    out += s ? (s.charAt(0).toUpperCase() + s.slice(1)) : '';
                } else if (cmd === 'ltrim') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).trimStart();
                } else if (cmd === 'rtrim') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).trimEnd();
                } else if (cmd === 'padstart' || cmd === 'padend') {
                    const s = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const len = Math.max(0, Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0));
                    const fill = parts.length > 3 ? evalCBS(parts[3] ?? ' ', ctx, depth + 1) : ' ';
                    out += cmd === 'padstart' ? s.padStart(len, fill) : s.padEnd(len, fill);
                } else if (cmd === 'repeat') {
                    const s = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const cnt = Math.max(0, Math.min(1000, Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0)));
                    out += s.repeat(cnt);
                } else if (cmd === 'reverse') {
                    const s = evalCBS(parts.slice(1).join('::'), ctx, depth + 1);
                    if (s.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(s);
                            if (Array.isArray(arr)) { out += JSON.stringify([...arr].reverse()); pos = closeAt + 2; continue; }
                        } catch {}
                    }
                    out += Array.from(s).reverse().join('');
                } else if (cmd === 'escape') {
                    out += escapeHtml(evalCBS(parts.slice(1).join('::'), ctx, depth + 1));
                } else if (cmd === 'unescape') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1)
                        .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, '&');
                } else if (cmd === 'dictelement' || cmd === 'dict_element' || cmd === 'object_element') {
                    const rawObj = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const key = evalCBS(parts[2] ?? '', ctx, depth + 1);
                    try {
                        const obj = JSON.parse(rawObj);
                        if (obj && typeof obj === 'object' && Object.prototype.hasOwnProperty.call(obj, key)) {
                            const v = obj[key];
                            out += typeof v === 'object' && v !== null ? JSON.stringify(v) : String(v ?? '');
                        }
                    } catch {}
                } else if (cmd === 'object_keys' || cmd === 'object_values') {
                    const rawObj = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    try {
                        const obj = JSON.parse(rawObj);
                        if (obj && typeof obj === 'object') {
                            out += JSON.stringify(cmd === 'object_keys' ? Object.keys(obj) : Object.values(obj));
                        } else out += '[]';
                    } catch { out += '[]'; }
                } else if (cmd === 'makedict' || cmd === 'dict') {
                    const dict = {};
                    for (const pair of parts.slice(1)) {
                        const ev = evalCBS(pair, ctx, depth + 1);
                        const eqIdx = ev.indexOf('=');
                        if (eqIdx > 0) dict[ev.slice(0, eqIdx).trim()] = ev.slice(eqIdx + 1);
                    }
                    out += JSON.stringify(dict);
                } else if (cmd === 'array_push') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    let arr = [];
                    try { const p = JSON.parse(rawArr); if (Array.isArray(p)) arr = p; } catch {}
                    for (const extra of parts.slice(2)) arr.push(evalCBS(extra, ctx, depth + 1));
                    out += JSON.stringify(arr);
                } else if (cmd === 'array_slice') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const start = Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0);
                    let arr = [];
                    try { const p = JSON.parse(rawArr); if (Array.isArray(p)) arr = p; } catch {}
                    if (parts.length > 3) {
                        const end = Math.trunc(Number(evalCBS(parts[3] ?? '0', ctx, depth + 1).trim()) || 0);
                        out += JSON.stringify(arr.slice(start, end));
                    } else {
                        out += JSON.stringify(arr.slice(start));
                    }
                } else if (cmd === 'array_includes') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const needle = evalCBS(parts[2] ?? '', ctx, depth + 1);
                    let ok = false;
                    try { const p = JSON.parse(rawArr); if (Array.isArray(p)) ok = p.some((x) => String(x) === needle); } catch {}
                    out += ok ? '1' : '0';
                } else if (cmd === 'range') {
                    const a = Math.trunc(Number(evalCBS(parts[1] ?? '0', ctx, depth + 1).trim()) || 0);
                    const b = parts.length > 2 ? Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0) : a;
                    const s = parts.length > 2 ? a : 0;
                    const e = parts.length > 2 ? b : a;
                    const step = parts.length > 3 ? (Math.trunc(Number(evalCBS(parts[3] ?? '1', ctx, depth + 1).trim()) || 1) || 1) : (s <= e ? 1 : -1);
                    const res = [];
                    for (let v = s; step > 0 ? v < e : v > e; v += step) {
                        if (res.length >= 2000) break;
                        res.push(v);
                    }
                    out += JSON.stringify(res);
                } else if (cmd === 'spread') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    try {
                        const p = JSON.parse(rawArr);
                        if (Array.isArray(p)) out += p.join('::');
                    } catch {}
                } else if (cmd === 'call') {
                    if ((ctx.callStack || 0) <= 20) {
                        const argData = parts.slice(1).map((p) => evalCBS(p, ctx, depth + 1));
                        const funcName = String(argData[0] || '').trim();
                        const fn = ctx.functions && ctx.functions.get(funcName);
                        if (fn) {
                            let fnBody = fn.data;
                            for (let ai = 0; ai < argData.length; ai += 1) {
                                fnBody = fnBody.split(`{{arg::${ai}}}`).join(String(argData[ai] ?? ''));
                            }
                            out += evalCBS(fnBody, { ...ctx, callArgs: argData, callStack: (ctx.callStack || 0) + 1 }, depth + 1);
                        }
                    }
                } else if (cmd === 'arg') {
                    const idx = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    if (Array.isArray(ctx.callArgs) && Number.isInteger(idx) && idx >= 0 && idx < ctx.callArgs.length) {
                        out += String(ctx.callArgs[idx] ?? '');
                    }
                } else {
                    out += str.slice(openAt, closeAt + 2);
                }

                pos = closeAt + 2;
            }
            return out;
        }

