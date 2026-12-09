// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ---- Intl (ECMA-402) Pure-JS Shim ----
  if (typeof globalThis.Intl === 'undefined') {
    const DEFAULT_LOCALE = 'en-US';
    const CURRENCY_SYMBOLS = {
      USD: '$',
      KRW: '₩',
      EUR: '€',
      JPY: '¥',
      GBP: '£',
      CNY: 'CN¥',
      CHF: 'CHF',
      CAD: 'CA$',
      AUD: 'A$',
      TWD: 'NT$',
      INR: '₹',
      RUB: '₽',
      BRL: 'R$',
    };
    const SUPPORTED_CALENDARS = ['gregory', 'iso8601', 'buddhist', 'japanese', 'roc'];
    const SUPPORTED_COLLATIONS = ['default', 'emoji', 'eor', 'pinyin', 'stroke', 'unihan', 'zhuyin'];
    const SUPPORTED_CURRENCIES = Object.keys(CURRENCY_SYMBOLS).concat(['HKD', 'MXN', 'NOK', 'NZD', 'PLN', 'SEK', 'SGD', 'THB', 'TRY', 'VND', 'ZAR']);
    const SUPPORTED_NUMBERING_SYSTEMS = ['latn', 'arab', 'deva', 'hanidec'];
    const SUPPORTED_TIMEZONES = [
      'UTC',
      'Asia/Seoul',
      'Asia/Tokyo',
      'Asia/Shanghai',
      'Asia/Kolkata',
      'Europe/London',
      'Europe/Berlin',
      'Europe/Paris',
      'Europe/Helsinki',
      'America/New_York',
      'America/Chicago',
      'America/Denver',
      'America/Los_Angeles',
    ];
    const SUPPORTED_UNITS = [
      'acre', 'bit', 'byte', 'celsius', 'centimeter', 'day', 'degree',
      'fahrenheit', 'fluid-ounce', 'foot', 'gallon', 'gigabit', 'gigabyte',
      'gram', 'hectare', 'hour', 'inch', 'kilobit', 'kilobyte', 'kilogram',
      'kilometer', 'liter', 'megabit', 'megabyte', 'meter', 'microsecond',
      'mile', 'mile-scandinavian', 'milliliter', 'millimeter', 'millisecond',
      'minute', 'month', 'ounce', 'percent', 'petabyte', 'pound', 'second',
      'stone', 'terabit', 'terabyte', 'week', 'yard', 'year',
    ];

    function inferDefaultTimeZone() {
      const off = new Date().getTimezoneOffset();
      switch (off) {
        case 0: return 'UTC';
        case -540: return 'Asia/Seoul';
        case -480: return 'Asia/Shanghai';
        case -330: return 'Asia/Kolkata';
        case -60: return 'Europe/Berlin';
        case -120: return 'Europe/Helsinki';
        case 300:
        case 240: return 'America/New_York';
        case 360: return 'America/Chicago';
        case 420: return 'America/Denver';
        case 480: return 'America/Los_Angeles';
        default: return 'UTC';
      }
    }

    function canonicalizeTag(tag) {
      if (tag && typeof tag === 'object' && typeof tag.toString === 'function') {
        tag = tag.toString();
      }
      if (typeof tag !== 'string') throw new TypeError('Locale must be a string or Intl.Locale');
      const cleaned = tag.trim().replace(/_/g, '-');
      if (!cleaned) throw new RangeError(`Incorrect locale information provided: ${tag}`);
      const [mainPart, extPart] = cleaned.split(/-u-/i);
      const subtags = mainPart.split('-');
      if (!subtags[0] || !/^[a-zA-Z]{2,8}$/.test(subtags[0])) {
        throw new RangeError(`Incorrect locale information provided: ${tag}`);
      }
      const out = [subtags[0].toLowerCase()];
      for (let i = 1; i < subtags.length; i += 1) {
        const s = subtags[i];
        if (!s || !/^[a-zA-Z0-9]{1,8}$/.test(s)) {
          throw new RangeError(`Incorrect locale information provided: ${tag}`);
        }
        if (s.length === 4 && /^[a-zA-Z]{4}$/.test(s)) {
          out.push(s[0].toUpperCase() + s.slice(1).toLowerCase());
        } else if ((s.length === 2 && /^[a-zA-Z]{2}$/.test(s)) || (s.length === 3 && /^[0-9]{3}$/.test(s))) {
          out.push(s.toUpperCase());
        } else {
          out.push(s.toLowerCase());
        }
      }
      let base = out.join('-');
      if (extPart !== undefined) {
        base += `-u-${extPart.toLowerCase()}`;
      }
      return base;
    }

    function getCanonicalLocales(locales) {
      if (locales === undefined) return [];
      const arr = (typeof locales === 'string' || (locales && typeof locales === 'object' && locales instanceof IntlLocale))
        ? [locales]
        : Array.from(locales);
      const seen = [];
      for (const item of arr) {
        const canon = canonicalizeTag(item);
        if (!seen.includes(canon)) seen.push(canon);
      }
      return seen;
    }

    function resolveSingleLocale(locales) {
      try {
        const list = getCanonicalLocales(locales);
        return list.length ? list[0] : DEFAULT_LOCALE;
      } catch (e) {
        if (e instanceof RangeError || e instanceof TypeError) throw e;
        return DEFAULT_LOCALE;
      }
    }

    function supportedLocalesOf(locales) {
      return getCanonicalLocales(locales);
    }

    function supportedValuesOf(key) {
      switch (String(key)) {
        case 'calendar': return SUPPORTED_CALENDARS.slice();
        case 'collation': return SUPPORTED_COLLATIONS.slice();
        case 'currency': return SUPPORTED_CURRENCIES.slice();
        case 'numberingSystem': return SUPPORTED_NUMBERING_SYSTEMS.slice();
        case 'timeZone': return SUPPORTED_TIMEZONES.slice();
        case 'unit': return SUPPORTED_UNITS.slice();
        default: throw new RangeError(`Invalid key : ${key}`);
      }
    }

    // ---- Intl.Locale ----
    function IntlLocale(tag, options) {
      if (!(this instanceof IntlLocale)) {
        throw new TypeError("Constructor Intl.Locale requires 'new'");
      }
      const canon = canonicalizeTag(tag);
      const [mainPart, uExt] = canon.split('-u-');
      const parts = mainPart.split('-');
      let idx = 1;
      const language = parts[0];
      let script = undefined;
      let region = undefined;
      if (parts[idx] && /^[A-Z][a-z]{3}$/.test(parts[idx])) {
        script = parts[idx];
        idx += 1;
      }
      if (parts[idx] && (/^[A-Z]{2}$/.test(parts[idx]) || /^[0-9]{3}$/.test(parts[idx]))) {
        region = parts[idx];
        idx += 1;
      }
      const extMap = {};
      if (uExt) {
        const tokens = uExt.split('-');
        for (let i = 0; i < tokens.length; i += 1) {
          const k = tokens[i];
          if (k.length === 2 && tokens[i + 1] && tokens[i + 1].length > 2) {
            extMap[k] = tokens[i + 1];
            i += 1;
          }
        }
      }
      const opts = options && typeof options === 'object' ? options : {};
      const finalLang = opts.language ? String(opts.language).toLowerCase() : language;
      const optScriptStr = opts.script !== undefined && opts.script !== null ? String(opts.script) : '';
      const finalScript = optScriptStr ? (optScriptStr[0].toUpperCase() + optScriptStr.slice(1).toLowerCase()) : script;
      const finalRegion = opts.region ? String(opts.region).toUpperCase() : region;
      const baseName = [finalLang, finalScript, finalRegion].filter(Boolean).join('-');

      this.baseName = baseName;
      this.language = finalLang;
      this.script = finalScript;
      this.region = finalRegion;
      this.calendar = opts.calendar || extMap.ca || undefined;
      this.collation = opts.collation || extMap.co || undefined;
      this.hourCycle = opts.hourCycle || extMap.hc || undefined;
      this.numberingSystem = opts.numberingSystem || extMap.nu || undefined;
      this.caseFirst = opts.caseFirst || extMap.kf || undefined;
      this.numeric = opts.numeric !== undefined ? Boolean(opts.numeric) : (extMap.kn === 'true' ? true : (extMap.kn === 'false' ? false : false));

      const extPairs = [];
      if (this.calendar) extPairs.push(`ca-${this.calendar}`);
      if (this.collation) extPairs.push(`co-${this.collation}`);
      if (this.hourCycle) extPairs.push(`hc-${this.hourCycle}`);
      if (this.caseFirst) extPairs.push(`kf-${this.caseFirst}`);
      if (this.numeric) extPairs.push('kn-true');
      if (this.numberingSystem) extPairs.push(`nu-${this.numberingSystem}`);
      this._full = extPairs.length ? `${baseName}-u-${extPairs.join('-')}` : baseName;
    }
    IntlLocale.prototype.toString = function() { return this._full; };
    IntlLocale.prototype.maximize = function() {
      const defScript = this.script || (this.language === 'ko' ? 'Kore' : (this.language === 'ja' ? 'Jpan' : (this.language === 'zh' ? 'Hans' : 'Latn')));
      const defRegion = this.region || (this.language === 'ko' ? 'KR' : (this.language === 'ja' ? 'JP' : (this.language === 'zh' ? 'CN' : 'US')));
      return new IntlLocale([this.language, defScript, defRegion].join('-'), {
        calendar: this.calendar,
        collation: this.collation,
        hourCycle: this.hourCycle,
        numberingSystem: this.numberingSystem,
        caseFirst: this.caseFirst,
        numeric: this.numeric,
      });
    };
    IntlLocale.prototype.minimize = function() {
      return new IntlLocale(this.language, {
        calendar: this.calendar,
        collation: this.collation,
        hourCycle: this.hourCycle,
        numberingSystem: this.numberingSystem,
        caseFirst: this.caseFirst,
        numeric: this.numeric,
      });
    };

    // ---- Intl.DateTimeFormat ----
    const EN_MONTHS_LONG = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
    const EN_MONTHS_SHORT = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
    const EN_DAYS_LONG = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
    const EN_DAYS_SHORT = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
    const KO_DAYS_SHORT = ['일', '월', '화', '수', '목', '금', '토'];
    const KO_DAYS_LONG = ['일요일', '월요일', '화요일', '수요일', '목요일', '금요일', '토요일'];

    function pad2(n) { return String(Math.trunc(n)).padStart(2, '0'); }

    function isUtcZone(tz) {
      const upper = String(tz || '').toUpperCase();
      return upper === 'UTC' || upper === 'GMT' || upper === 'ETC/UTC' || upper === 'ETC/GMT';
    }

    function DateTimeFormat(locales, options) {
      if (!(this instanceof DateTimeFormat)) {
        return new DateTimeFormat(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const tz = opts.timeZone ? String(opts.timeZone) : inferDefaultTimeZone();
      const hasDateStyle = Boolean(opts.dateStyle);
      const hasTimeStyle = Boolean(opts.timeStyle);
      const hasAnyField = Boolean(
        opts.weekday || opts.era || opts.year || opts.month || opts.day ||
        opts.hour || opts.minute || opts.second || opts.fractionalSecondDigits ||
        opts.timeZoneName || hasDateStyle || hasTimeStyle
      );

      const resolved = {
        locale,
        calendar: opts.calendar || 'gregory',
        numberingSystem: opts.numberingSystem || 'latn',
        timeZone: tz,
      };
      if (opts.hourCycle) resolved.hourCycle = opts.hourCycle;
      if (opts.hour12 !== undefined) resolved.hour12 = Boolean(opts.hour12);

      if (hasDateStyle) {
        resolved.dateStyle = opts.dateStyle;
        resolved.year = 'numeric';
        resolved.month = opts.dateStyle === 'full' || opts.dateStyle === 'long' ? 'long' : (opts.dateStyle === 'medium' ? 'short' : 'numeric');
        resolved.day = 'numeric';
        if (opts.dateStyle === 'full') resolved.weekday = 'long';
      }
      if (hasTimeStyle) {
        resolved.timeStyle = opts.timeStyle;
        resolved.hour = 'numeric';
        resolved.minute = '2-digit';
        if (opts.timeStyle !== 'short') resolved.second = '2-digit';
        if (opts.timeStyle === 'full' || opts.timeStyle === 'long') resolved.timeZoneName = 'short';
      }
      for (const f of ['weekday', 'era', 'year', 'month', 'day', 'hour', 'minute', 'second', 'timeZoneName']) {
        if (opts[f] !== undefined) resolved[f] = opts[f];
      }
      if (opts.fractionalSecondDigits !== undefined) {
        resolved.fractionalSecondDigits = Number(opts.fractionalSecondDigits);
      }
      if (!hasAnyField) {
        resolved.year = 'numeric';
        resolved.month = 'numeric';
        resolved.day = 'numeric';
      }
      if (resolved.hour !== undefined && resolved.hour12 === undefined) {
        resolved.hour12 = resolved.hourCycle ? (resolved.hourCycle === 'h11' || resolved.hourCycle === 'h12') : !locale.startsWith('en-GB');
      }

      const isKo = locale.toLowerCase().startsWith('ko');
      const useUtc = isUtcZone(tz);

      const buildParts = (input) => {
        const d = input === undefined ? new Date() : (input instanceof Date ? input : new Date(Number(input)));
        if (Number.isNaN(d.getTime())) throw new RangeError('Invalid time value');
        const yr = useUtc ? d.getUTCFullYear() : d.getFullYear();
        const mo = useUtc ? d.getUTCMonth() : d.getMonth();
        const dy = useUtc ? d.getUTCDate() : d.getDate();
        const wd = useUtc ? d.getUTCDay() : d.getDay();
        const hr24 = useUtc ? d.getUTCHours() : d.getHours();
        const mn = useUtc ? d.getUTCMinutes() : d.getMinutes();
        const sc = useUtc ? d.getUTCSeconds() : d.getSeconds();
        const ms = useUtc ? d.getUTCMilliseconds() : d.getMilliseconds();

        const parts = [];
        const addDateParts = () => {
          const hasYear = Boolean(resolved.year);
          const hasMonth = Boolean(resolved.month);
          const hasDay = Boolean(resolved.day);
          if (!hasYear && !hasMonth && !hasDay) return;

          if (resolved.weekday) {
            const wName = isKo
              ? (resolved.weekday === 'long' ? KO_DAYS_LONG[wd] : KO_DAYS_SHORT[wd])
              : (resolved.weekday === 'long' ? EN_DAYS_LONG[wd] : (resolved.weekday === 'narrow' ? EN_DAYS_SHORT[wd][0] : EN_DAYS_SHORT[wd]));
            parts.push({ type: 'weekday', value: wName });
            parts.push({ type: 'literal', value: ', ' });
          }

          const yStr = hasYear ? (resolved.year === '2-digit' ? pad2(Math.abs(yr) % 100) : String(yr)) : '';
          const mStr = hasMonth
            ? (resolved.month === 'long'
              ? (isKo ? `${mo + 1}월` : EN_MONTHS_LONG[mo])
              : (resolved.month === 'short'
                ? (isKo ? `${mo + 1}월` : EN_MONTHS_SHORT[mo])
                : (resolved.month === 'narrow'
                  ? (isKo ? `${mo + 1}` : EN_MONTHS_SHORT[mo][0])
                  : (resolved.month === '2-digit' ? pad2(mo + 1) : String(mo + 1)))))
            : '';
          const dStr = hasDay ? (resolved.day === '2-digit' ? pad2(dy) : String(dy)) : '';

          if (isKo) {
            if (hasYear) { parts.push({ type: 'year', value: yStr }); parts.push({ type: 'literal', value: '. ' }); }
            if (hasMonth) { parts.push({ type: 'month', value: mStr }); parts.push({ type: 'literal', value: '. ' }); }
            if (hasDay) { parts.push({ type: 'day', value: dStr }); parts.push({ type: 'literal', value: '.' }); }
          } else if (resolved.month === 'long' || resolved.month === 'short') {
            if (hasMonth) parts.push({ type: 'month', value: mStr });
            if (hasMonth && hasDay) parts.push({ type: 'literal', value: ' ' });
            if (hasDay) parts.push({ type: 'day', value: dStr });
            if ((hasMonth || hasDay) && hasYear) parts.push({ type: 'literal', value: ', ' });
            if (hasYear) parts.push({ type: 'year', value: yStr });
          } else {
            if (hasMonth) parts.push({ type: 'month', value: mStr });
            if (hasMonth && (hasDay || hasYear)) parts.push({ type: 'literal', value: '/' });
            if (hasDay) parts.push({ type: 'day', value: dStr });
            if (hasDay && hasYear) parts.push({ type: 'literal', value: '/' });
            if (hasYear) parts.push({ type: 'year', value: yStr });
          }
        };

        const addTimeParts = () => {
          const hasH = Boolean(resolved.hour);
          const hasM = Boolean(resolved.minute);
          const hasS = Boolean(resolved.second);
          if (!hasH && !hasM && !hasS) return;
          if (parts.length) parts.push({ type: 'literal', value: ', ' });

          let dispHour = hr24;
          let dayPeriod = null;
          if (resolved.hour12) {
            dayPeriod = hr24 >= 12 ? (isKo ? '오후' : 'PM') : (isKo ? '오전' : 'AM');
            dispHour = hr24 % 12;
            if (dispHour === 0) dispHour = 12;
          }
          if (dayPeriod && isKo) {
            parts.push({ type: 'dayPeriod', value: dayPeriod });
            parts.push({ type: 'literal', value: ' ' });
          }
          if (hasH) parts.push({ type: 'hour', value: resolved.hour === '2-digit' ? pad2(dispHour) : String(dispHour) });
          if (hasH && hasM) parts.push({ type: 'literal', value: ':' });
          if (hasM) parts.push({ type: 'minute', value: resolved.minute === '2-digit' || hasH ? pad2(mn) : String(mn) });
          if (hasM && hasS) parts.push({ type: 'literal', value: ':' });
          if (hasS) parts.push({ type: 'second', value: resolved.second === '2-digit' || hasM ? pad2(sc) : String(sc) });
          if (resolved.fractionalSecondDigits) {
            const fsd = Math.min(3, Math.max(1, resolved.fractionalSecondDigits));
            parts.push({ type: 'literal', value: '.' });
            parts.push({ type: 'fractionalSecond', value: String(ms).padStart(3, '0').slice(0, fsd) });
          }
          if (dayPeriod && !isKo) {
            parts.push({ type: 'literal', value: ' ' });
            parts.push({ type: 'dayPeriod', value: dayPeriod });
          }
          if (resolved.timeZoneName) {
            parts.push({ type: 'literal', value: ' ' });
            parts.push({ type: 'timeZoneName', value: useUtc ? 'UTC' : tz });
          }
        };

        if (!resolved.year && !resolved.month && !resolved.day && resolved.weekday) {
          const wName = isKo
            ? (resolved.weekday === 'long' ? KO_DAYS_LONG[wd] : KO_DAYS_SHORT[wd])
            : (resolved.weekday === 'long' ? EN_DAYS_LONG[wd] : (resolved.weekday === 'narrow' ? EN_DAYS_SHORT[wd][0] : EN_DAYS_SHORT[wd]));
          parts.push({ type: 'weekday', value: wName });
        } else {
          addDateParts();
        }
        addTimeParts();
        if (resolved.era) {
          parts.push({ type: 'literal', value: ' ' });
          parts.push({ type: 'era', value: yr >= 0 ? 'AD' : 'BC' });
        }
        return parts;
      };

      this._resolved = resolved;
      this._buildParts = buildParts;
      this.formatToParts = (date) => this._buildParts(date);
      this.format = (date) => this._buildParts(date).map((p) => p.value).join('');
      this.formatRange = (start, end) => `${this.format(start)} – ${this.format(end)}`;
      this.formatRangeToParts = (start, end) => DateTimeFormat.prototype.formatRangeToParts.call(this, start, end);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    DateTimeFormat.prototype.formatToParts = function(date) { return this._buildParts(date); };
    DateTimeFormat.prototype.format = function(date) { return this._buildParts(date).map((p) => p.value).join(''); };
    DateTimeFormat.prototype.formatRange = function(start, end) { return `${DateTimeFormat.prototype.format.call(this, start)} – ${DateTimeFormat.prototype.format.call(this, end)}`; };
    DateTimeFormat.prototype.formatRangeToParts = function(start, end) {
      return [
        ...this._buildParts(start).map((p) => ({ ...p, source: 'startRange' })),
        { type: 'literal', value: ' – ', source: 'shared' },
        ...this._buildParts(end).map((p) => ({ ...p, source: 'endRange' })),
      ];
    };
    DateTimeFormat.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    DateTimeFormat.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.NumberFormat ----
    function NumberFormat(locales, options) {
      if (!(this instanceof NumberFormat)) {
        return new NumberFormat(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const style = opts.style || 'decimal';
      const notation = opts.notation || 'standard';
      const currency = opts.currency ? String(opts.currency).toUpperCase() : undefined;
      if (style === 'currency' && !currency) {
        throw new TypeError('Currency code is required with currency style.');
      }
      const unit = opts.unit ? String(opts.unit) : undefined;
      if (style === 'unit' && !unit) {
        throw new TypeError('Unit is required with unit style.');
      }
      const zeroFracCurrency = currency === 'KRW' || currency === 'JPY' || currency === 'VND';
      const minInt = opts.minimumIntegerDigits !== undefined ? Number(opts.minimumIntegerDigits) : 1;
      const hasSig = opts.minimumSignificantDigits !== undefined || opts.maximumSignificantDigits !== undefined;
      const minFrac = opts.minimumFractionDigits !== undefined
        ? Number(opts.minimumFractionDigits)
        : (style === 'currency' ? (zeroFracCurrency ? 0 : 2) : 0);
      const maxFrac = opts.maximumFractionDigits !== undefined
        ? Math.max(minFrac, Number(opts.maximumFractionDigits))
        : (style === 'currency'
          ? (zeroFracCurrency ? 0 : Math.max(minFrac, 2))
          : (style === 'percent' ? Math.max(minFrac, 0) : (notation === 'compact' ? Math.max(minFrac, 1) : Math.max(minFrac, 3))));
      const useGrouping = opts.useGrouping !== false && opts.useGrouping !== 'false';
      const signDisplay = opts.signDisplay || 'auto';
      const resolved = {
        locale,
        numberingSystem: opts.numberingSystem || 'latn',
        style,
        useGrouping,
        minimumIntegerDigits: minInt,
        minimumFractionDigits: minFrac,
        maximumFractionDigits: maxFrac,
        notation,
        signDisplay,
      };
      if (currency) {
        resolved.currency = currency;
        resolved.currencyDisplay = opts.currencyDisplay || 'symbol';
        resolved.currencySign = opts.currencySign || 'standard';
      }
      if (unit) {
        resolved.unit = unit;
        resolved.unitDisplay = opts.unitDisplay || 'short';
      }
      if (opts.minimumSignificantDigits !== undefined) resolved.minimumSignificantDigits = Number(opts.minimumSignificantDigits);
      if (opts.maximumSignificantDigits !== undefined) resolved.maximumSignificantDigits = Number(opts.maximumSignificantDigits);
      if (notation === 'compact') resolved.compactDisplay = opts.compactDisplay || 'short';

      const buildParts = (rawVal) => {
        const isBig = typeof rawVal === 'bigint';
        const num = isBig ? Number(rawVal) : Number(rawVal);
        const parts = [];
        if (Number.isNaN(num)) {
          parts.push({ type: 'nan', value: 'NaN' });
          return parts;
        }
        const isNeg = Object.is(num, -0) || num < 0;
        const showPlus = !isNeg && (signDisplay === 'always' || (signDisplay === 'exceptZero' && num !== 0));
        if (isNeg && signDisplay !== 'never') parts.push({ type: 'minusSign', value: '-' });
        else if (showPlus) parts.push({ type: 'plusSign', value: '+' });

        if (!Number.isFinite(num)) {
          parts.push({ type: 'infinity', value: '∞' });
          return parts;
        }

        let mag = Math.abs(num);
        if (style === 'percent') mag *= 100;

        let compactSuffix = '';
        let expSuffix = '';
        if (notation === 'compact' && mag >= 1000) {
          const absDiv = mag >= 1e12 ? [1e12, 'T'] : (mag >= 1e9 ? [1e9, 'B'] : (mag >= 1e6 ? [1e6, 'M'] : [1e3, 'K']));
          mag /= absDiv[0];
          compactSuffix = absDiv[1];
        } else if (notation === 'scientific' || notation === 'engineering') {
          if (mag === 0) {
            expSuffix = 'E0';
          } else {
            let exp = Math.floor(Math.log10(mag));
            if (notation === 'engineering') exp = Math.floor(exp / 3) * 3;
            mag /= Math.pow(10, exp);
            expSuffix = `E${exp}`;
          }
        }

        const currSym = style === 'currency'
          ? (resolved.currencyDisplay === 'code' || resolved.currencyDisplay === 'name' ? `${currency} ` : (CURRENCY_SYMBOLS[currency] || `${currency} `))
          : '';
        if (style === 'currency') parts.push({ type: 'currency', value: currSym.trimEnd() });
        if (style === 'currency' && currSym.endsWith(' ')) parts.push({ type: 'literal', value: ' ' });

        let fixed;
        if (hasSig) {
          const maxSig = resolved.maximumSignificantDigits || 21;
          fixed = String(Number(mag.toPrecision(Math.min(21, Math.max(1, maxSig)))));
        } else {
          const clampedMax = Math.min(20, Math.max(0, maxFrac));
          fixed = mag.toFixed(clampedMax);
          if (clampedMax > minFrac && fixed.includes('.')) {
            const [iPart, fPart] = fixed.split('.');
            let trimmedF = fPart.replace(/0+$/, '');
            if (trimmedF.length < minFrac) trimmedF = fPart.slice(0, minFrac);
            fixed = trimmedF ? `${iPart}.${trimmedF}` : iPart;
          }
        }

        const [intRaw, fracPart] = fixed.split('.');
        const intPadded = intRaw.padStart(minInt, '0');
        if (useGrouping && intPadded.length > 3) {
          const firstLen = intPadded.length % 3 || 3;
          parts.push({ type: 'integer', value: intPadded.slice(0, firstLen) });
          for (let idx = firstLen; idx < intPadded.length; idx += 3) {
            parts.push({ type: 'group', value: ',' });
            parts.push({ type: 'integer', value: intPadded.slice(idx, idx + 3) });
          }
        } else {
          parts.push({ type: 'integer', value: intPadded });
        }

        if (fracPart !== undefined && fracPart.length > 0) {
          parts.push({ type: 'decimal', value: '.' });
          parts.push({ type: 'fraction', value: fracPart });
        }

        if (compactSuffix) parts.push({ type: 'compact', value: compactSuffix });
        if (expSuffix) {
          parts.push({ type: 'exponentSeparator', value: 'E' });
          const eNum = expSuffix.slice(1);
          if (eNum.startsWith('-')) {
            parts.push({ type: 'exponentMinusSign', value: '-' });
            parts.push({ type: 'exponentInteger', value: eNum.slice(1) });
          } else {
            parts.push({ type: 'exponentInteger', value: eNum });
          }
        }
        if (style === 'percent') parts.push({ type: 'percentSign', value: '%' });
        if (style === 'unit') {
          parts.push({ type: 'literal', value: ' ' });
          parts.push({ type: 'unit', value: unit });
        }
        return parts;
      };

      this._resolved = resolved;
      this._buildParts = buildParts;
      this.formatToParts = (v) => this._buildParts(v);
      this.format = (v) => this._buildParts(v).map((p) => p.value).join('');
      this.formatRange = (a, b) => `${this.format(a)}–${this.format(b)}`;
      this.formatRangeToParts = (a, b) => NumberFormat.prototype.formatRangeToParts.call(this, a, b);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    NumberFormat.prototype.formatToParts = function(v) { return this._buildParts(v); };
    NumberFormat.prototype.format = function(v) { return this._buildParts(v).map((p) => p.value).join(''); };
    NumberFormat.prototype.formatRange = function(a, b) { return `${NumberFormat.prototype.format.call(this, a)}–${NumberFormat.prototype.format.call(this, b)}`; };
    NumberFormat.prototype.formatRangeToParts = function(a, b) {
      return [
        ...this._buildParts(a).map((p) => ({ ...p, source: 'startRange' })),
        { type: 'literal', value: '–', source: 'shared' },
        ...this._buildParts(b).map((p) => ({ ...p, source: 'endRange' })),
      ];
    };
    NumberFormat.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    NumberFormat.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.Collator ----
    function Collator(locales, options) {
      if (!(this instanceof Collator)) {
        return new Collator(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const resolved = {
        locale,
        usage: opts.usage || 'sort',
        sensitivity: opts.sensitivity || 'variant',
        ignorePunctuation: Boolean(opts.ignorePunctuation),
        collation: opts.collation || 'default',
        numeric: Boolean(opts.numeric),
        caseFirst: opts.caseFirst || 'false',
      };

      const norm = (s) => {
        let out = String(s);
        if (resolved.ignorePunctuation) {
          out = out.replace(/[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~]/g, '');
        }
        if (resolved.sensitivity === 'base') {
          out = out.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
        } else if (resolved.sensitivity === 'accent') {
          out = out.toLowerCase();
        } else if (resolved.sensitivity === 'case') {
          out = out.normalize('NFD').replace(/[\u0300-\u036f]/g, '');
        }
        return out;
      };

      const cmpStrings = (a, b) => {
        const sa = norm(a);
        const sb = norm(b);
        if (resolved.numeric) {
          const ta = sa.match(/\d+|\D+/g) || [];
          const tb = sb.match(/\d+|\D+/g) || [];
          const len = Math.min(ta.length, tb.length);
          for (let i = 0; i < len; i += 1) {
            const xa = ta[i], xb = tb[i];
            const na = /^\d+$/.test(xa), nb = /^\d+$/.test(xb);
            if (na && nb) {
              const diff = Number(xa) - Number(xb);
              if (diff !== 0) return diff < 0 ? -1 : 1;
              if (xa.length !== xb.length) return xa.length < xb.length ? -1 : 1;
            } else if (xa !== xb) {
              return xa < xb ? -1 : 1;
            }
          }
          return ta.length === tb.length ? 0 : (ta.length < tb.length ? -1 : 1);
        }
        return sa === sb ? 0 : (sa < sb ? -1 : 1);
      };

      this._resolved = resolved;
      this._compare = cmpStrings;
      this.compare = (a, b) => this._compare(a, b);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    Collator.prototype.compare = function(a, b) { return this._compare(a, b); };
    Collator.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    Collator.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.PluralRules ----
    function PluralRules(locales, options) {
      if (!(this instanceof PluralRules)) {
        return new PluralRules(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const type = opts.type || 'cardinal';
      const resolved = {
        locale,
        type,
        minimumIntegerDigits: opts.minimumIntegerDigits !== undefined ? Number(opts.minimumIntegerDigits) : 1,
        minimumFractionDigits: opts.minimumFractionDigits !== undefined ? Number(opts.minimumFractionDigits) : 0,
        maximumFractionDigits: opts.maximumFractionDigits !== undefined ? Number(opts.maximumFractionDigits) : 3,
        pluralCategories: type === 'ordinal' ? ['one', 'two', 'few', 'other'] : ['one', 'other'],
      };
      this._resolved = resolved;
      this._select = (value) => {
        const n = Math.abs(Number(value));
        const lang = locale.split('-')[0].toLowerCase();
        if (lang === 'ko' || lang === 'ja' || lang === 'zh') return 'other';
        if (type === 'ordinal') {
          const mod10 = n % 10;
          const mod100 = n % 100;
          if (mod10 === 1 && mod100 !== 11) return 'one';
          if (mod10 === 2 && mod100 !== 12) return 'two';
          if (mod10 === 3 && mod100 !== 13) return 'few';
          return 'other';
        }
        return n === 1 ? 'one' : 'other';
      };
      this.select = (value) => this._select(value);
      this.selectRange = (_start, end) => this._select(end);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    PluralRules.prototype.select = function(value) { return this._select(value); };
    PluralRules.prototype.selectRange = function(_start, end) { return this._select(end); };
    PluralRules.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    PluralRules.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.RelativeTimeFormat ----
    const KO_REL_UNITS = {
      second: '초',
      minute: '분',
      hour: '시간',
      day: '일',
      week: '주',
      month: '개월',
      quarter: '분기',
      year: '년',
    };

    function RelativeTimeFormat(locales, options) {
      if (!(this instanceof RelativeTimeFormat)) {
        return new RelativeTimeFormat(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const numeric = opts.numeric || 'always';
      const style = opts.style || 'long';
      const resolved = { locale, style, numeric, numberingSystem: 'latn' };
      const isKo = locale.toLowerCase().startsWith('ko');

      const buildParts = (value, unit) => {
        const val = Number(value);
        const u = String(unit || '').replace(/s$/, '');
        if (!Number.isFinite(val)) throw new RangeError('Value must be finite');
        if (numeric === 'auto') {
          if (u === 'day') {
            if (val === 0) return [{ type: 'literal', value: isKo ? '오늘' : 'today' }];
            if (val === -1) return [{ type: 'literal', value: isKo ? '어제' : 'yesterday' }];
            if (val === 1) return [{ type: 'literal', value: isKo ? '내일' : 'tomorrow' }];
          } else if (u === 'second' && val === 0) {
            return [{ type: 'literal', value: isKo ? '지금' : 'now' }];
          } else if (val === 0 && (u === 'week' || u === 'month' || u === 'year')) {
            const koThis = u === 'week' ? '이번 주' : (u === 'month' ? '이번 달' : '올해');
            return [{ type: 'literal', value: isKo ? koThis : `this ${u}` }];
          } else if (val === -1 && (u === 'week' || u === 'month' || u === 'year')) {
            const koLast = u === 'week' ? '지난주' : (u === 'month' ? '지난달' : '작년');
            return [{ type: 'literal', value: isKo ? koLast : `last ${u}` }];
          } else if (val === 1 && (u === 'week' || u === 'month' || u === 'year')) {
            const koNext = u === 'week' ? '다음 주' : (u === 'month' ? '다음 달' : '내년');
            return [{ type: 'literal', value: isKo ? koNext : `next ${u}` }];
          }
        }
        const abs = Math.abs(val);
        const numStr = String(abs);
        if (isKo) {
          const ku = KO_REL_UNITS[u] || u;
          return val < 0
            ? [{ type: 'integer', value: numStr, unit: u }, { type: 'literal', value: `${ku} 전` }]
            : [{ type: 'integer', value: numStr, unit: u }, { type: 'literal', value: `${ku} 후` }];
        }
        const enUnit = abs === 1 ? u : `${u}s`;
        return val < 0
          ? [{ type: 'integer', value: numStr, unit: u }, { type: 'literal', value: ` ${enUnit} ago` }]
          : [{ type: 'literal', value: 'in ' }, { type: 'integer', value: numStr, unit: u }, { type: 'literal', value: ` ${enUnit}` }];
      };

      this._resolved = resolved;
      this._buildParts = buildParts;
      this.formatToParts = (v, u) => this._buildParts(v, u);
      this.format = (v, u) => this._buildParts(v, u).map((p) => p.value).join('');
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    RelativeTimeFormat.prototype.formatToParts = function(v, u) { return this._buildParts(v, u); };
    RelativeTimeFormat.prototype.format = function(v, u) { return this._buildParts(v, u).map((p) => p.value).join(''); };
    RelativeTimeFormat.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    RelativeTimeFormat.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.ListFormat ----
    function ListFormat(locales, options) {
      if (!(this instanceof ListFormat)) {
        return new ListFormat(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const type = opts.type || 'conjunction';
      const style = opts.style || 'long';
      const resolved = { locale, type, style };
      const isKo = locale.toLowerCase().startsWith('ko');

      const buildParts = (iterable) => {
        const items = Array.from(iterable || []).map((x) => String(x));
        if (items.length === 0) return [];
        if (items.length === 1) return [{ type: 'element', value: items[0] }];
        if (items.length === 2) {
          const joiner = type === 'disjunction' ? (isKo ? ' 또는 ' : ' or ') : (type === 'unit' ? (style === 'narrow' ? ' ' : ', ') : (isKo ? ' 및 ' : ' and '));
          return [
            { type: 'element', value: items[0] },
            { type: 'literal', value: joiner },
            { type: 'element', value: items[1] },
          ];
        }
        const parts = [];
        for (let i = 0; i < items.length; i += 1) {
          if (i > 0) {
            const sep = i === items.length - 1
              ? (type === 'disjunction' ? (isKo ? ' 또는 ' : ', or ') : (type === 'unit' ? ', ' : (isKo ? ' 및 ' : ', and ')))
              : ', ';
            parts.push({ type: 'literal', value: sep });
          }
          parts.push({ type: 'element', value: items[i] });
        }
        return parts;
      };

      this._resolved = resolved;
      this._buildParts = buildParts;
      this.formatToParts = (list) => this._buildParts(list);
      this.format = (list) => this._buildParts(list).map((p) => p.value).join('');
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    ListFormat.prototype.formatToParts = function(list) { return this._buildParts(list); };
    ListFormat.prototype.format = function(list) { return this._buildParts(list).map((p) => p.value).join(''); };
    ListFormat.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    ListFormat.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.DisplayNames ----
    const LANG_NAMES = {
      en: 'English', ko: 'Korean', ja: 'Japanese', zh: 'Chinese',
      fr: 'French', de: 'German', es: 'Spanish', ru: 'Russian',
      pt: 'Portuguese', it: 'Italian', vi: 'Vietnamese', th: 'Thai',
    };
    const REGION_NAMES = {
      US: 'United States', KR: 'South Korea', JP: 'Japan', CN: 'China',
      GB: 'United Kingdom', DE: 'Germany', FR: 'France', CA: 'Canada',
      AU: 'Australia', TW: 'Taiwan', IN: 'India',
    };

    function DisplayNames(locales, options) {
      if (!(this instanceof DisplayNames)) {
        return new DisplayNames(locales, options);
      }
      const opts = options && typeof options === 'object' ? options : null;
      if (!opts || !opts.type) {
        throw new TypeError('DisplayNames requires options.type');
      }
      const locale = resolveSingleLocale(locales);
      const resolved = {
        locale,
        style: opts.style || 'long',
        type: String(opts.type),
        fallback: opts.fallback || 'code',
      };
      this._resolved = resolved;
      this._of = (code) => {
        const s = String(code);
        if (resolved.type === 'language') {
          return LANG_NAMES[s.toLowerCase()] || (resolved.fallback === 'none' ? undefined : s);
        }
        if (resolved.type === 'region') {
          return REGION_NAMES[s.toUpperCase()] || (resolved.fallback === 'none' ? undefined : s);
        }
        if (resolved.type === 'currency') {
          const cu = s.toUpperCase();
          return CURRENCY_SYMBOLS[cu] ? `${cu}` : (resolved.fallback === 'none' ? undefined : s);
        }
        return resolved.fallback === 'none' ? undefined : s;
      };
      this.of = (code) => this._of(code);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    DisplayNames.prototype.of = function(code) { return this._of(code); };
    DisplayNames.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    DisplayNames.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.Segmenter ----
    function isCombiningOrExtendCp(cp) {
      return (cp >= 0x0300 && cp <= 0x036f)
        || (cp >= 0x1ab0 && cp <= 0x1aff)
        || (cp >= 0x1dc0 && cp <= 0x1dff)
        || (cp >= 0x20d0 && cp <= 0x20ff)
        || (cp >= 0xfe00 && cp <= 0xfe0f)
        || (cp >= 0xfe20 && cp <= 0xfe2f)
        || (cp >= 0x1f3fb && cp <= 0x1f3ff);
    }

    function isWordLikeCp(cp) {
      if ((cp >= 0x30 && cp <= 0x39) || (cp >= 0x41 && cp <= 0x5a) || (cp >= 0x61 && cp <= 0x7a)) return true;
      if (cp === 0x5f) return true; // '_'
      if ((cp >= 0xc0 && cp <= 0x024f) || (cp >= 0x0370 && cp <= 0x052f)) return true; // Latin-ext, Greek, Cyrillic
      if ((cp >= 0xac00 && cp <= 0xd7af) || (cp >= 0x1100 && cp <= 0x11ff) || (cp >= 0x3130 && cp <= 0x318f)) return true; // Hangul
      if ((cp >= 0x3040 && cp <= 0x30ff) || (cp >= 0x31f0 && cp <= 0x31ff)) return true; // Hiragana / Katakana
      if ((cp >= 0x4e00 && cp <= 0x9fff) || (cp >= 0x3400 && cp <= 0x4dbf)) return true; // CJK
      return false;
    }

    function isWhitespaceCp(cp) {
      return cp === 0x20 || cp === 0x09 || cp === 0x0a || cp === 0x0d || cp === 0x0b || cp === 0x0c || cp === 0xa0 || cp === 0x3000;
    }

    function segmentGraphemes(str) {
      const out = [];
      let i = 0;
      while (i < str.length) {
        const start = i;
        let cp = str.codePointAt(i);
        i += cp > 0xffff ? 2 : 1;
        while (i < str.length) {
          const nextCp = str.codePointAt(i);
          if (nextCp === 0x200d) {
            i += 1;
            if (i < str.length) {
              const after = str.codePointAt(i);
              i += after > 0xffff ? 2 : 1;
            }
            continue;
          }
          if (isCombiningOrExtendCp(nextCp)) {
            i += nextCp > 0xffff ? 2 : 1;
            continue;
          }
          if (cp === 0x0d && nextCp === 0x0a) {
            i += 1;
            continue;
          }
          break;
        }
        out.push({ segment: str.slice(start, i), index: start, input: str });
      }
      return out;
    }

    function segmentWords(str) {
      const out = [];
      let i = 0;
      while (i < str.length) {
        const start = i;
        const cp = str.codePointAt(i);
        const step = cp > 0xffff ? 2 : 1;
        if (isWordLikeCp(cp)) {
          i += step;
          while (i < str.length) {
            const ncp = str.codePointAt(i);
            if (isWordLikeCp(ncp) || isCombiningOrExtendCp(ncp)) {
              i += ncp > 0xffff ? 2 : 1;
            } else {
              break;
            }
          }
          out.push({ segment: str.slice(start, i), index: start, input: str, isWordLike: true });
        } else if (isWhitespaceCp(cp)) {
          i += step;
          while (i < str.length) {
            const ncp = str.codePointAt(i);
            if (isWhitespaceCp(ncp)) i += ncp > 0xffff ? 2 : 1;
            else break;
          }
          out.push({ segment: str.slice(start, i), index: start, input: str, isWordLike: false });
        } else {
          i += step;
          out.push({ segment: str.slice(start, i), index: start, input: str, isWordLike: false });
        }
      }
      return out;
    }

    function segmentSentences(str) {
      const out = [];
      let start = 0;
      for (let i = 0; i < str.length; i += 1) {
        const ch = str[i];
        if (ch === '.' || ch === '!' || ch === '?' || ch === '。' || ch === '！' || ch === '？' || ch === '\n') {
          let end = i + 1;
          while (end < str.length && (str[end] === ' ' || str[end] === '\t')) end += 1;
          out.push({ segment: str.slice(start, end), index: start, input: str });
          start = end;
          i = end - 1;
        }
      }
      if (start < str.length) {
        out.push({ segment: str.slice(start), index: start, input: str });
      }
      return out;
    }

    function Segmenter(locales, options) {
      if (!(this instanceof Segmenter)) {
        return new Segmenter(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const granularity = opts.granularity || 'grapheme';
      if (granularity !== 'grapheme' && granularity !== 'word' && granularity !== 'sentence') {
        throw new RangeError(`Invalid granularity: ${granularity}`);
      }
      const resolved = { locale, granularity };
      this._resolved = resolved;
      this._segment = (input) => {
        const str = String(input ?? '');
        const items = granularity === 'word'
          ? segmentWords(str)
          : (granularity === 'sentence' ? segmentSentences(str) : segmentGraphemes(str));
        return {
          [Symbol.iterator]() { return items.values(); },
          containing(codeUnitIndex) {
            const idx = Math.trunc(Number(codeUnitIndex) || 0);
            if (idx < 0 || idx >= str.length) return undefined;
            for (const seg of items) {
              if (idx >= seg.index && idx < seg.index + seg.segment.length) return seg;
            }
            return undefined;
          },
        };
      };
      this.resolvedOptions = () => ({ ...this._resolved });
      this.segment = (input) => this._segment(input);
    }
    Segmenter.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    Segmenter.prototype.segment = function(input) { return this._segment(input); };
    Segmenter.supportedLocalesOf = supportedLocalesOf;

    const IntlObj = {
      Collator,
      DateTimeFormat,
      DisplayNames,
      ListFormat,
      Locale: IntlLocale,
      NumberFormat,
      PluralRules,
      RelativeTimeFormat,
      Segmenter,
      getCanonicalLocales,
      supportedValuesOf,
      [Symbol.toStringTag]: 'Intl',
    };
    globalThis.Intl = IntlObj;

    // Wire locale-aware prototype methods to Intl when locales/options are supplied
    const origNumToLocale = Number.prototype.toLocaleString;
    Number.prototype.toLocaleString = function(locales, options) {
      if (locales === undefined && options === undefined && typeof origNumToLocale === 'function') {
        try { return origNumToLocale.call(this); } catch (_) {}
      }
      try {
        return new IntlObj.NumberFormat(locales, options).format(Number(this));
      } catch (_) {
        return String(Number(this));
      }
    };

    const origDateToLocale = Date.prototype.toLocaleString;
    Date.prototype.toLocaleString = function(locales, options) {
      try {
        return new IntlObj.DateTimeFormat(locales, {
          year: 'numeric',
          month: 'numeric',
          day: 'numeric',
          hour: 'numeric',
          minute: '2-digit',
          second: '2-digit',
          ...(options || {}),
        }).format(this);
      } catch (_) {
        return typeof origDateToLocale === 'function' ? origDateToLocale.call(this) : this.toString();
      }
    };

    const origDateToLocaleDate = Date.prototype.toLocaleDateString;
    Date.prototype.toLocaleDateString = function(locales, options) {
      try {
        return new IntlObj.DateTimeFormat(locales, {
          year: 'numeric',
          month: 'numeric',
          day: 'numeric',
          ...(options || {}),
        }).format(this);
      } catch (_) {
        return typeof origDateToLocaleDate === 'function' ? origDateToLocaleDate.call(this) : this.toDateString();
      }
    };

    const origDateToLocaleTime = Date.prototype.toLocaleTimeString;
    Date.prototype.toLocaleTimeString = function(locales, options) {
      try {
        return new IntlObj.DateTimeFormat(locales, {
          hour: 'numeric',
          minute: '2-digit',
          second: '2-digit',
          ...(options || {}),
        }).format(this);
      } catch (_) {
        return typeof origDateToLocaleTime === 'function' ? origDateToLocaleTime.call(this) : this.toTimeString();
      }
    };

    const origLocaleCompare = String.prototype.localeCompare;
    String.prototype.localeCompare = function(that, locales, options) {
      if (locales === undefined && options === undefined && typeof origLocaleCompare === 'function') {
        try { return origLocaleCompare.call(this, that); } catch (_) {}
      }
      try {
        return new IntlObj.Collator(locales, options).compare(String(this), String(that));
      } catch (_) {
        return String(this) < String(that) ? -1 : (String(this) > String(that) ? 1 : 0);
      }
    };
  }
})();
