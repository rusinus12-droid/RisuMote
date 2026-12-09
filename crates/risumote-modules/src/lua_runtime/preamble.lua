
json = require("json")
if rawget(_G, "null") == nil then
    rawset(_G, "null", json.null)
end

local __rsPromiseMeta = {
    __index = {
        await = function(self)
            return self.__val
        end
    },
    __tostring = function(self)
        return tostring(self.__val)
    end
}

local function __rsMakePromise(val)
    return setmetatable({ __rs_promise = true, __val = val }, __rsPromiseMeta)
end

function async(fn)
    return function(...)
        return __rsMakePromise(fn(...))
    end
end

__rsEditHandlers = {
    editRequest = {},
    editDisplay = {},
    editInput = {},
    editOutput = {},
}

function listenEdit(kind, fn)
    local k = tostring(kind or "")
    if type(fn) ~= "function" then return end
    if not __rsEditHandlers[k] then __rsEditHandlers[k] = {} end
    table.insert(__rsEditHandlers[k], fn)
end

local function __rsAwaitIfPromise(val)
    if type(val) == "table" or type(val) == "userdata" then
        local ok, awaitFn = pcall(function() return val.await end)
        if ok and type(awaitFn) == "function" then
            return val:await()
        end
    end
    return val
end

function __rsCallTrigger(fnName, ...)
    local fn = rawget(_G, fnName)
    if type(fn) ~= "function" then return nil end
    return __rsAwaitIfPromise(fn(...))
end

function __rsHasEditHandler(kind)
    local l = __rsEditHandlers[tostring(kind or "")]
    return l ~= nil and #l > 0
end

function __rsRunEditHandlers(kind, id, data, meta)
    local list = __rsEditHandlers[tostring(kind or "")]
    if not list or #list == 0 then
        return data
    end
    local cur = data
    for i = 1, #list do
        local fn = list[i]
        local res = __rsAwaitIfPromise(fn(id, cur, meta))
        if res ~= nil then
            cur = res
        end
    end
    return cur
end

function getState(id, name)
    local raw = getChatVar(id, "__" .. tostring(name or ""))
    if raw == nil or raw == "" or raw == "null" then
        return nil
    end
    local ok, decoded = pcall(json.decode, raw)
    if ok then return decoded end
    return nil
end

function setState(id, name, val)
    if val == nil then
        setChatVar(id, "__" .. tostring(name or ""), "null")
        return
    end
    setChatVar(id, "__" .. tostring(name or ""), json.encode(val))
end

function getFullChat(id)
    local raw = getFullChatMain(id)
    if not raw or raw == "" then return {} end
    local ok, decoded = pcall(json.decode, raw)
    if ok and type(decoded) == "table" then return decoded end
    return {}
end

function setFullChat(id, tbl)
    setFullChatMain(id, json.encode(tbl or {}))
end

function getRecentChats(id, count)
    local raw = getRecentChatsMain(id, tonumber(count) or 0)
    if not raw or raw == "" then return {} end
    local ok, decoded = pcall(json.decode, raw)
    if ok and type(decoded) == "table" then return decoded end
    return {}
end

function getChat(id, idx)
    local raw = getChatMain(id, idx)
    if not raw or raw == "" or raw == "null" then return nil end
    local ok, decoded = pcall(json.decode, raw)
    if ok then return decoded end
    return nil
end

function getLoreBooks(id, search)
    local raw = getLoreBooksMain(id, tostring(search or ""))
    if not raw or raw == "" then return {} end
    local ok, decoded = pcall(json.decode, raw)
    if ok and type(decoded) == "table" then return decoded end
    return {}
end

function loadLoreBooks(id, reserveTokens)
    local raw = loadLoreBooksMain(id, tonumber(reserveTokens) or 0)
    if not raw or raw == "" then return {} end
    local ok, decoded = pcall(json.decode, raw)
    if ok and type(decoded) == "table" then return decoded end
    return {}
end

function upsertLocalLoreBook(id, name, content, options)
    return upsertLocalLoreBookMain(id, tostring(name or ""), tostring(content or ""), json.encode(options or {}))
end

function getTokens(id, value)
    return __rsMakePromise(getTokensMain(id, value))
end

function alertConfirm(id, msg)
    return __rsMakePromise(alertConfirmMain(id, msg))
end

function alertInput(id, msg)
    return __rsMakePromise(alertInputMain(id, msg))
end

function alertSelect(id, options, msg)
    return __rsMakePromise(alertSelectMain(id, options, msg))
end

function generateImage(id, positive, negative, optionsArg)
    return __rsMakePromise(generateImageMain(id, positive, negative, optionsArg))
end

__rsResolvedMeta = {
    __index = {
        await = function(self)
            return self
        end
    }
}

local function __rsWrapLLMResult(resJson, fallbackMsg)
    local ok, decoded = pcall(json.decode, resJson)
    if ok and type(decoded) == "table" then
        return setmetatable(decoded, __rsResolvedMeta)
    end
    return setmetatable({ success = false, result = tostring(resJson or fallbackMsg) }, __rsResolvedMeta)
end

function LLM(id, prompt, useMultimodal, options)
    local pJson = type(prompt) == "string" and prompt or json.encode(prompt or {})
    local oJson = type(options) == "string" and options or json.encode(options or {})
    local resJson = LLMMain(id, pJson, useMultimodal == true, oJson)
    return __rsWrapLLMResult(resJson, "LLM decode error")
end

function axLLM(id, prompt, useMultimodal, options)
    local pJson = type(prompt) == "string" and prompt or json.encode(prompt or {})
    local oJson = type(options) == "string" and options or json.encode(options or {})
    local resJson = axLLMMain(id, pJson, useMultimodal == true, oJson)
    return __rsWrapLLMResult(resJson, "axLLM decode error")
end

function simpleLLM(id, prompt)
    local promptStr = tostring(prompt or "")
    local resJson = simpleLLMMain(id, promptStr)
    return __rsWrapLLMResult(resJson, "simpleLLM decode error")
end
