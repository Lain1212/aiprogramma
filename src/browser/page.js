(first) => {
  if (Object.hasOwn(globalThis, 'page')) return;

  const SKIP = /^(script|style|noscript|template|head|canvas|object|embed|audio|video|svg)$/;
  const MENU = 'nav,header,footer,[role=navigation],[role=banner],[role=contentinfo]';
  const DIALOG = 'dialog[open],[role=dialog],[role=alertdialog],[aria-modal=true]';
  const ACTIVE = 'a[href],button,input,select,textarea,[role=button],[role=link],[contenteditable]';
  const KEEP = /корзин|cart|basket|войти|вход|log ?in|sign ?in|профил|кабинет|account|заказ|order|избранн/i;
  const CARD = /\b(cvv2?|cvc2?)\b|card.?(num|no\b)|cc.?(num|exp|csc)|номер.{0,6}карт|срок действия/i;
  const CODE = /one.?time|verification.?code|\botp\b|\bpin\b|пин.?код|код.{0,12}(смс|sms|подтвержд)|код из|(смс|sms).{0,3}код/i;
  const ROBOT = /captcha|капч|не робот|not a robot|(символ|букв|цифр|текст|код)\S* с картинки/i;
  const ADS = /google_ads|aswift|doubleclick|googlesyndication|adfox/i;
  const LINES = 3000, LINKS = 7;

  const numbers = new WeakMap(), elements = new Map();
  let last = first, anchors = [];
  let all, out, places, done, links, named, title, line, mark, owner, muted, menu, cell;

  const clean = text => (text || '').replace(/[\u00ad\u200b-\u200f\u2060\ufeff]/g, '').replace(/\s+/g, ' ').trim();
  const cut = (text, n) => text.length > n ? text.slice(0, n) + '…' : text;
  const view = el => el.ownerDocument.defaultView;
  const up = el => el.parentElement || el.getRootNode().host || view(el)?.frameElement || null;
  const around = (el, selector) => {
    for (let at = el; at; at = up(at)) if (at.matches(selector)) return at;
    return null;
  };

  const boxed = el => {
    const box = el.getBoundingClientRect();
    return box.width > 1 && box.height > 1;
  };
  const visible = el => el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
  const shown = el => visible(el) && boxed(el);
  const solid = el => boxed(el) ? el : [...(el.labels || []), ...el.children].find(shown);
  const reachable = el => what(el) === 'check'
    ? el.checkVisibility() && boxed(el) || [...(el.labels || [])].some(shown)
    : visible(el) && !!solid(el);

  const words = el => {
    const texts = el.ownerDocument.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    let text = '';
    while (texts.nextNode()) {
      const inside = texts.currentNode.parentElement;
      if (!inside.closest('select,textarea,script,style')) text += ' ' + texts.currentNode.data;
    }
    return clean(text);
  };
  const referred = el => (el.getAttribute('aria-labelledby') || '').split(/\s+/)
    .map(id => id && el.getRootNode().getElementById?.(id)?.innerText || '').join(' ');
  const pressable = el => el.localName === 'input' && /^(submit|button|reset|image)$/.test(el.type);
  const editable = el => el.isContentEditable || /^(input|select|textarea)$/.test(el.localName);

  const name = el => {
    const own = pressable(el) ? el.value || el.alt
      : editable(el) ? [...(el.labels || [])].map(words).join(' ')
      : el.innerText;
    const icon = () => el.querySelector('img[alt]:not([alt=""])')?.alt || el.querySelector('svg title')?.textContent;
    const found = clean(own) || clean(el.getAttribute('aria-label')) || clean(referred(el))
      || clean(el.placeholder) || clean(el.title) || clean(icon());
    if (pressable(el)) return cut(found || (el.type === 'submit' ? 'Отправить' : ''), 100);
    return cut(found || (editable(el) ? el.name || el.id || '' : ''), 100);
  };

  const what = (el, style = view(el).getComputedStyle(el)) => {
    const tag = el.localName, role = el.getAttribute('role') || '';
    if (tag === 'a' && el.hasAttribute('href')) {
      return /^(#?|javascript:.*)$/is.test(el.getAttribute('href').trim()) ? 'button' : 'link';
    }
    if (tag === 'button' || tag === 'summary') return 'button';
    if (tag === 'select') return 'list';
    if (tag === 'textarea') return 'field';
    if (tag === 'input') {
      if (el.type === 'hidden') return '';
      if (el.type === 'file') return 'file';
      if (/^(checkbox|radio)$/.test(el.type)) return 'check';
      return pressable(el) ? 'button' : 'field';
    }
    if (el.isContentEditable) return el.parentElement?.isContentEditable ? '' : 'field';
    if (/^(checkbox|radio|switch|menuitemcheckbox|menuitemradio)$/.test(role)) return 'check';
    if (/^(button|menuitem|tab|option|combobox|treeitem)$/.test(role) || el.hasAttribute('onclick')) return 'button';
    if (role === 'link') return 'button';
    const hand = style.cursor === 'pointer' && el.parentElement
      && view(el).getComputedStyle(el.parentElement).cursor !== 'pointer';
    return hand && !el.closest('label,' + ACTIVE) && !el.querySelector(ACTIVE) && name(el) ? 'button' : '';
  };

  const number = el => {
    if (!numbers.has(el)) {
      numbers.set(el, last);
      elements.set(last++, new WeakRef(el));
    }
    return numbers.get(el);
  };
  const find = n => {
    const el = elements.get(n)?.deref();
    return el?.isConnected && view(el) && reachable(el) ? el : null;
  };
  const focused = () => {
    let el = document.activeElement;
    for (;;) {
      const inner = el?.shadowRoot?.activeElement || el?.contentDocument?.activeElement;
      if (!inner) return el;
      el = inner;
    }
  };

  const describe = (el, kind) => {
    const n = number(el), title = name(el), called = title && ` «${title}»`;
    const off = el.disabled || el.getAttribute('aria-disabled') === 'true' ? ', недоступно' : '';
    const on = key => el.getAttribute(key) === 'true';
    if (kind === 'check') {
      const round = el.type === 'radio' || /radio/.test(el.getAttribute('role'));
      return `[${n}] ${round ? 'выбор' : 'флажок'}${called}: ${el.checked || on('aria-checked') ? 'да' : 'нет'}${off}`;
    }
    if (kind === 'list') {
      const options = [...el.options].filter(o => !o.disabled).map(o => clean(o.label));
      const rest = options.length > 12 ? ` и ещё ${options.length - 12}` : '';
      const now = [...el.selectedOptions].map(o => clean(o.label)).join(', ');
      return `[${n}] список${called} = ${now || 'не выбрано'}; варианты: ${options.slice(0, 12).join('; ')}${rest}${off}`;
    }
    if (kind === 'file') return `[${n}] выбор файла${called}${off}`;
    if (kind === 'field') {
      const hidden = el.type === 'password', value = el.isContentEditable ? el.innerText : el.value;
      const now = !clean(value) ? ', пусто' : hidden ? ', заполнено' : ` = "${cut(clean(value), 200)}"`;
      return `[${n}] поле${hidden ? ' пароля' : ''}${called}${now}${off}`;
    }
    const chosen = on('aria-selected') || on('aria-pressed') ? ', выбрано' : '';
    return `[${n}] кнопка${called || ' без названия'}${chosen}${off}`;
  };

  const say = (text, el) => {
    if (!/\S/.test(text)) return void (line && !line.endsWith(' ') && (line += ' '));
    if (mark) line += (line && !line.endsWith(' ') ? ' ' : '') + mark;
    mark = '';
    line += text;
    owner ||= el;
  };
  const flush = () => {
    if (cell) return say(' ');
    const text = clean(line);
    if (/[\p{L}\p{N}]/u.test(text)) {
      out.push(cut(text, 3000));
      places.push(owner);
    }
    line = '';
    owner = null;
  };

  const inside = el => {
    if (el.shadowRoot) return el.shadowRoot.childNodes;
    const given = el.localName === 'slot' ? el.assignedNodes({ flatten: true }) : [];
    return given.length ? given : el.childNodes;
  };
  const content = (el, silent) => {
    for (const node of [...inside(el)]) {
      if (node.nodeType === 1) walk(node);
      else if (node.nodeType === 3 && !silent && !muted) say(node.data, el);
    }
  };

  const frame = el => {
    if (!shown(el) || ADS.test(`${el.id} ${el.name} ${el.src}`)) return;
    const box = el.getBoundingClientRect(), inner = el.contentDocument;
    if (/captcha|challenges\.cloudflare/i.test(el.src) && !/size=invisible/.test(el.src)) {
      say('Здесь проверка «я не робот», её проходит сам пользователь', el);
    } else if (inner?.body) {
      walk(inner.body);
    } else if (!mark && box.width > 200 && box.height > 100 && el.src) {
      say(`(вставка с сайта ${new URL(el.src, location).host})`, el);
    }
  };

  // У ссылки без названия показываем короткий адрес, если она ведёт по этому же сайту: это значок.
  const place = el => {
    named ||= new Set([...document.links].filter(other => clean(other.textContent)).map(other => other.href));
    const own = el.host === location.host && !el.search && el.pathname.length < 40;
    return own && el.pathname !== '/' && !named.has(el.href) ? el.pathname : '';
  };
  const link = el => {
    const now = name(el), key = el.href + ' ' + now, twin = now.length > 20 && title.startsWith(now.slice(0, 40));
    title = now;
    if (links.has(key) || twin || !now && !place(el)) return;
    if (menu && !KEEP.test(now) && ++menu.count > LINKS) return void menu.hidden++;
    links.add(key);
    const quiet = muted;
    muted = 0;
    mark += `[${number(el)}] `;
    const own = mark;
    content(el);
    if (mark === own) say(now || place(el), el);
    muted = quiet;
  };

  const element = (el, style) => {
    const kind = what(el, style), before = mark;
    if (kind && !reachable(el)) return content(el);
    if (kind === 'link') return link(el);
    if (kind === 'button' && el.innerText?.length > 100) {
      mark += `[${number(el)}] `;
      return content(el);
    }
    if (kind) {
      done.add(el);
      say(' ', el);
      say(describe(el, kind), el);
      return say(' ', el);
    }
    if (el.localName === 'iframe') return frame(el);
    if (el.localName === 'br') return flush();
    if (el.localName === 'label' && el.control && reachable(el.control)) {
      const control = el.control;
      if (what(control) === 'check' && !done.has(control)) {
        say(' ', el);
        say(describe(control, 'check'), el);
        say(' ', el);
        done.add(control);
      }
      muted++;
      content(el);
      return void muted--;
    }
    const struck = /^(s|del|strike)$/.test(el.localName) || style.textDecorationLine.includes('line-through');
    if (struck && !el.querySelector(ACTIVE)) {
      const old = clean(el.innerText);
      return void (old && say(` ~~${old}~~ `, el));
    }
    if (/^h[1-3]$/.test(el.localName) && !mark && !line) mark = '# ';
    const own = mark;
    content(el, style.visibility !== 'visible');
    if (mark === own) mark = before;
  };

  // Копейки часто набраны мелко и без точки: 129 и рядом 99.
  const cents = (el, style) => {
    if (!/\d$/.test(line) || !/^\s*\d\d\s*$/.test(el.textContent)) return false;
    const near = view(el).getComputedStyle(el.previousElementSibling || el.parentElement);
    return parseFloat(style.fontSize) < parseFloat(near.fontSize) * .9;
  };
  // Для чтения вслух рядом с красиво набранной ценой прячут её же обычным текстом.
  const spoken = el => {
    const pretty = el.nextElementSibling;
    if (muted || pretty?.getAttribute('aria-hidden') !== 'true' || !clean(el.textContent)) return;
    say(` ${el.textContent} `, el);
    done.add(pretty);
  };

  // Немые ролики на страницах крутят для красоты.
  const media = el => {
    if (!(el.duration > 5) || el.muted || !shown(el)) return;
    flush();
    say(`${el.localName === 'audio' ? 'Звук' : 'Видео'}: ${el.paused ? 'на паузе' : 'играет'}`, el);
    flush();
  };

  const walk = el => {
    if (/^(audio|video)$/.test(el.localName)) return media(el);
    if (done.has(el) || SKIP.test(el.localName) || out.length >= LINES) return;
    const style = view(el).getComputedStyle(el), bare = style.display === 'contents';
    if (style.display === 'none' || !bare && !el.checkVisibility()) return;
    if (style.opacity === '0' && what(el, style) !== 'check') return;
    const inline = /^(inline|contents|ruby)/.test(style.display);
    if (!bare && !inline && el.localName !== 'body') {
      const box = el.getBoundingClientRect(), clipped = style.overflow !== 'visible';
      if (clipped && (box.width <= 1 || box.height <= 1)) return spoken(el);
      if (box.width > 0 && box.right + view(el).scrollX <= 0) return spoken(el);
    }
    const outer = menu;
    if (!all && !menu && el.matches(MENU)) menu = { count: 0, hidden: 0 };
    if (style.display === 'table-cell') {
      if (line) say(' | ', el);
      const whole = cell;
      cell ||= el.innerText.length < 100;
      element(el, style);
      cell = whole;
    } else {
      if (!inline) flush();
      else if (cents(el, style)) line += '.';
      else if (style.display !== 'inline' && !bare) say(' ', el);
      element(el, style);
      if (!inline) flush();
      else if (style.display !== 'inline' && !bare) say(' ', el);
    }
    if (menu !== outer) {
      if (menu.hidden) {
        flush();
        say(`…и ещё ссылок в меню: ${menu.hidden}`, el);
        flush();
      }
      menu = outer;
    }
  };

  const top = () => [...document.querySelectorAll(DIALOG)].filter(shown).at(-1);

  const hit = (doc, x, y) => {
    let el = doc.elementFromPoint(x, y);
    while (el?.shadowRoot) {
      const inner = el.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === el) break;
      el = inner;
    }
    return el;
  };
  const open = (el, x, y) => {
    for (;;) {
      const top = hit(el.ownerDocument, x, y), labels = [...(el.labels || [])];
      let at = top;
      while (at && at !== el && !labels.includes(at)) at = up(at);
      if (!at) return { cover: top };
      const holder = view(el).frameElement;
      if (!holder) return { x, y };
      const box = holder.getBoundingClientRect();
      x += box.left + holder.clientLeft;
      y += box.top + holder.clientTop;
      el = holder;
    }
  };

  const changed = el => {
    for (const type of ['input', 'change']) el.dispatchEvent(new Event(type, { bubbles: true, composed: true }));
  };
  const marks = el => [el.name, el.id, el.placeholder, el.autocomplete, name(el)].join(' ');
  const hunts = el => el.type === 'search' || el.name === 'q' || /searchbox/.test(el.getAttribute('role') || '')
    || !!around(el, '[role=search],search') || /search|query|поиск|найти|ищ|искать/i.test(marks(el));
  const secret = el => el.type === 'password' || /cc-|one-time-code/.test(el.autocomplete)
    || CARD.test(marks(el)) || CODE.test(marks(el))
    || el.maxLength > 0 && el.maxLength < 9 && /(^|\s)(код|code)(\s|$)/i.test(marks(el));

  // Обычное присваивание не годится: имя page занимает любой элемент с id="page".
  const value = {
    look(whole) {
      all = whole;
      [out, places, done, links, named, title] = [[], [], new Set(), new Set(), null, ''];
      [line, mark, owner, muted, menu, cell] = ['', '', null, 0, null, false];
      const over = top();
      if (over) {
        say('Поверх страницы открыто окно:', over);
        flush();
        walk(over);
        flush();
        say('Под этим окном:', over);
        flush();
        done.add(over);
      }
      if (document.body) walk(document.body);
      flush();
      if (!whole) anchors = places;
      return { title: cut(clean(document.title), 120), url: location.href, lines: out, next: last, hidden: document.hidden };
    },

    hunter() {
      const found = [...elements.keys()].find(n => { const el = find(n); return el && what(el) === 'field' && !el.disabled && hunts(el); });
      return found ?? 0;
    },

    // Небольшие модели называют кнопку словами вместо номера.
    seek(text, field) {
      const all = [...elements.keys()].map(n => [n, find(n)]).filter(([, el]) => el && what(el));
      const tell = ([n, el]) => what(el) === 'link' ? `[${n}] ссылка «${name(el)}»` : describe(el, what(el));
      const many = found => ({ many: found.slice(0, 12).map(tell).join('; ') });
      if (field) {
        const now = focused();
        if (now && /^(field|list)$/.test(what(now))) return { n: number(now) };
        const fields = all.filter(([, el]) => /^(field|list)$/.test(what(el)) && !el.disabled);
        return fields.length === 1 ? { n: fields[0][0] } : many(fields);
      }
      const want = clean(text).toLowerCase();
      if (!want) return many([]);
      const called = all.map(item => [...item, name(item[1]).toLowerCase()]);
      for (const fits of [title => title === want, title => title.startsWith(want), title => title.includes(want)]) {
        const found = called.filter(([, , title]) => fits(title)), first = found[0]?.[1];
        const same = first?.href && found.every(([, el]) => el.href === first.href);
        if (found.length === 1 || same) return { n: found[0][0] };
        if (found.length) return many(found);
      }
      return many([]);
    },

    aim(n) {
      const el = n ? find(n) : focused();
      if (!el) return null;
      const kind = what(el) || 'page', form = el.form || el.closest('form'), dialog = around(el, DIALOG);
      const inputs = form ? [...form.elements].filter(field => field.localName === 'input') : [];
      const send = form?.querySelector('button:not([type=button]):not([type=reset]),input[type=submit],input[type=image]');
      const label = kind === 'page' ? '' : name(el), own = key => el.getAttribute(key) || '';
      const icon = label ? [] : [el.id, own('class'), own('data-testid'), own('data-qa'), own('data-icon')];
      return {
        kind,
        label,
        hint: cut(clean([own('aria-label'), own('title'), own('formaction'), ...icon].join(' ')), 200),
        about: dialog ? cut(clean(dialog.innerText), 300) : '',
        href: kind === 'link' ? el.href : '',
        submit: send ? name(send) : '',
        secret: kind === 'field' && secret(el),
        card: inputs.some(field => /cc-/.test(field.autocomplete) || CARD.test(marks(field))),
        search: kind === 'field' && hunts(el),
        many: el.localName === 'textarea' || el.isContentEditable,
        quiet: el.localName === 'summary' || own('role') === 'tab'
          || el.hasAttribute('aria-expanded') || el.hasAttribute('aria-haspopup'),
        // Класс g-recaptcha бывает и у обычной кнопки: так сайт проверяет посетителя незаметно.
        robot: ROBOT.test(marks(el)) || ROBOT.test(own('class').replace('g-recaptcha', '')),
      };
    },

    point(n) {
      let el = find(n);
      if (!el) return null;
      if (el.disabled) return { off: true };
      el = solid(el);
      el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      let cover = null;
      for (const box of [...el.getClientRects()].filter(box => box.width > 1 && box.height > 1).slice(0, 3)) {
        for (const [dx, dy] of [[.5, .5], [.2, .5], [.8, .5], [.5, .2], [.5, .8]]) {
          const spot = open(el, box.left + box.width * dx, box.top + box.height * dy);
          if (!spot.cover && spot.x !== undefined) return spot;
          cover ||= spot.cover;
        }
      }
      return { cover: cut(clean(cover?.innerText) || cover?.localName || 'край окна', 100) };
    },

    fill(n, text) {
      const el = n ? find(n) : focused();
      if (!el) return null;
      const kind = what(el);
      if (el.disabled || el.readOnly) return { no: 'Это поле сейчас нельзя менять' };
      if (kind === 'list') {
        const want = clean(text).toLowerCase(), options = [...el.options].filter(o => !o.disabled);
        const fits = test => options.find(o => test(clean(o.label).toLowerCase()));
        const option = fits(o => o === want) || fits(o => o.startsWith(want)) || fits(o => o.includes(want));
        if (!want || !option) {
          return { no: `Такого варианта нет. Есть: ${options.map(o => clean(o.label)).slice(0, 40).join('; ')}` };
        }
        option.selected = true;
        changed(el);
        return { ready: true };
      }
      if (kind !== 'field') return { no: 'Сюда нельзя печатать. Кнопки, ссылки и флажки нажимай через click' };
      if (/^(date|time|month|week|datetime-local|color|range)$/.test(el.type)) {
        el.focus();
        el.value = text;
        if (text && !el.value) {
          const form = { date: '2026-12-31', time: '09:30', month: '2026-12', week: '2026-W05', 'datetime-local': '2026-12-31T09:30' };
          return { no: `Поле не приняло «${text}». Нужен вид ${form[el.type] || '#ff0000'}` };
        }
        changed(el);
        return { ready: true };
      }
      return { ready: false, n: number(el) };
    },

    pick(n) {
      const el = find(n) || focused();
      if (!el) return null;
      el.focus();
      if (el.select) el.select();
      else el.ownerDocument.getSelection().selectAllChildren(el);
      return true;
    },

    show(i) {
      anchors[i]?.scrollIntoView({ block: 'start', behavior: 'instant' });
      return true;
    },
  };
  Object.defineProperty(globalThis, 'page', { value });
}
