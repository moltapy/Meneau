"use strict";

(() => {
  const root = document.documentElement;
  const lang = root.lang;
  const tr = (en, zh) => lang === "zh-CN" ? zh : en;
  const base = root.dataset.root;
  const byId = id => document.getElementById(id);
  const all = selector => [...document.querySelectorAll(selector)];
  const themes = ["dark", "light", "high-contrast"];

  function preference(key, value) {
    try {
      if (value === undefined) return localStorage.getItem(key);
      localStorage.setItem(key, value);
    } catch {
      // Reading local files and private browsing may deny storage.
    }
  }

  // Run from the head before first paint. The complete page also works without JS.
  function setTheme(value) {
    const theme = themes.includes(value) ? value :
      (window.matchMedia?.("(prefers-color-scheme: light)").matches ? "light" : "dark");
    root.dataset.theme = theme;
    const button = byId("theme-toggle");
    if (!button) return;
    const name = tr(["Dark", "Light", "High contrast"], ["暗色", "亮色", "高对比度"])[themes.indexOf(theme)];
    button.title = tr("Change theme · ", "切换主题 · ") + name;
    button.setAttribute("aria-label", button.title);
  }
  setTheme(preference("meneau-theme"));

  function preferences() {
    setTheme(root.dataset.theme);
    byId("theme-toggle").addEventListener("click", () => {
      const next = (themes.indexOf(root.dataset.theme) + 1) % themes.length;
      setTheme(themes[next]);
      preference("meneau-theme", themes[next]);
    });
    window.addEventListener("storage", event => {
      if (event.key === "meneau-theme") setTheme(event.newValue);
    });
    window.addEventListener("pageshow", event => {
      if (!event.persisted) return;
      setTheme(preference("meneau-theme") || root.dataset.theme);
      if (byId("lang-toggle")) preference("meneau-lang", tr("en", "zh"));
    });
    const toggle = byId("lang-toggle");
    if (!toggle) return;
    preference("meneau-lang", tr("en", "zh"));
    const target = toggle.getAttribute("href");
    function updateLink() {
      const hash = location.hash;
      toggle.setAttribute("href", target + (hash && byId(hash.slice(1)) ? hash : ""));
    }
    window.addEventListener("hashchange", updateLink);
    updateLink();
  }

  function copyButton(button) {
    const initial = button.textContent;
    let attempt = 0;
    button.addEventListener("click", async () => {
      const ticket = ++attempt;
      const code = button.closest("figure").querySelector("code");
      let success = false;
      try {
        await navigator.clipboard.writeText(code.textContent);
        success = true;
      } catch {
        if (ticket !== attempt) return;
        window.getSelection?.()?.selectAllChildren(code);
      }
      if (ticket !== attempt) return;
      button.textContent = success ? tr("Copied", "已复制") : tr("Press Ctrl/Cmd+C", "按 Ctrl/Cmd+C 复制");
      setTimeout(() => {
        if (ticket === attempt) button.textContent = initial;
      }, success ? 1600 : 4000);
    });
  }

  function setupDialog(id) {
    const dialog = byId(id);
    byId(id + "-close").addEventListener("click", () => dialog.close());
    dialog.addEventListener("click", event => {
      if (event.target !== dialog) return;
      const box = dialog.getBoundingClientRect();
      if (event.clientX < box.left || event.clientX > box.right ||
          event.clientY < box.top || event.clientY > box.bottom) dialog.close();
    });
    return dialog;
  }

  function navigation() {
    const sidebar = byId("sidebar");
    if (!sidebar) return;
    const rail = byId("rail");
    const active = sidebar.querySelector('[aria-current="page"]');
    if (active.offsetTop + active.offsetHeight > rail.clientHeight) {
      rail.scrollTop = active.offsetTop - rail.clientHeight / 2;
    }
    const drawer = setupDialog("drawer");
    const menu = byId("menu-toggle");
    menu.addEventListener("click", () => {
      drawer.append(sidebar);
      menu.setAttribute("aria-expanded", "true");
      drawer.showModal();
      active.scrollIntoView({ block: "nearest" });
    });
    drawer.addEventListener("close", () => {
      rail.append(sidebar);
      menu.setAttribute("aria-expanded", "false");
      menu.focus();
    });
    window.matchMedia?.("(min-width: 900px)").addEventListener("change", event => {
      if (event.matches && drawer.open) drawer.close();
    });
    const compact = byId("compact-toc");
    compact.addEventListener("click", event => {
      if (event.target.closest("a")) compact.open = false;
    });
    const links = all("#toc a");
    const headings = links.map(a => byId(a.hash.slice(1)));
    let current = -1;
    function updateCurrent() {
      let index = 0;
      headings.forEach((heading, i) => {
        if (heading.getBoundingClientRect().top <= 112) index = i;
      });
      if (window.scrollY > 0 && window.innerHeight + window.scrollY >= root.scrollHeight - 2) {
        index = headings.length - 1;
      }
      if (current === index || !links[index]) return;
      links[current]?.removeAttribute("aria-current");
      links[index].setAttribute("aria-current", "location");
      current = index;
      const toc = byId("toc");
      if (toc.scrollHeight > toc.clientHeight) {
        const top = links[index].offsetTop;
        if (top < toc.scrollTop || top + links[index].offsetHeight > toc.scrollTop + toc.clientHeight) {
          toc.scrollTop = top - toc.clientHeight / 2;
        }
      }
    }
    updateCurrent();
    if ("IntersectionObserver" in window) {
      const observer = new IntersectionObserver(updateCurrent, { rootMargin: "-110px 0px 0px 0px" });
      headings.forEach(h => observer.observe(h));
    }
    // Also handle short sections, the last heading, and browsers without observers.
    window.addEventListener("scroll", updateCurrent, { passive: true });
    window.addEventListener("resize", updateCurrent);
  }

  function normalize(text) {
    return text.normalize("NFKC").toLowerCase().trim();
  }

  function searchDocs() {
    const dialog = setupDialog("search");
    const query = byId("query");
    const results = byId("results");
    const entries = window.MENEAU_DOCS_INDEX.map(item => ({
      item, heading: normalize(item.heading), title: normalize(item.title),
      keywords: item.keywords.map(normalize), body: normalize(item.excerpt),
    }));
    const bilingual = !byId("lang-toggle");
    let candidates = [];
    let selected = 0;

    function rank(term) {
      const grams = term.match(/[\u3400-\u9fff]{2,}/g)?.flatMap(word =>
        [...word.slice(1)].map((_, i) => word.slice(i, i + 2))) || [];
      return entries.map(({ item, heading, title, keywords, body }) => {
        let score = 0;
        if (!term) score = item.anchor ? 0 : 1;
        else if (heading === term || title === term && !item.anchor) score = 100;
        else if (heading.includes(term)) score = 80;
        else if (!item.anchor && keywords.includes(term)) score = 60;
        else if (body.includes(term)) score = 50;
        else if (!item.anchor && keywords.some(word => word.includes(term))) score = 40;
        else if (title.includes(term)) score = 30;
        else if (grams.length) {
          score = grams.filter(g => heading.includes(g) || body.includes(g)).length / grams.length * 20;
          if (score < 10) score = 0;
        }
        if (score && !bilingual && item.lang === lang) score += 100;
        return { score, item };
      }).filter(entry => entry.score).sort((a, b) => b.score - a.score).slice(0, 12);
    }

    function select(index) {
      if (!candidates.length) return;
      candidates[selected].setAttribute("aria-selected", "false");
      selected = (index + candidates.length) % candidates.length;
      const active = candidates[selected];
      active.setAttribute("aria-selected", "true");
      query.setAttribute("aria-activedescendant", active.id);
      active.scrollIntoView({ block: "nearest" });
    }

    function render() {
      const term = normalize(query.value);
      candidates = rank(term).map(({ item }, index) => {
        const link = document.createElement("a");
        link.href = base + item.lang + "/" + item.id + ".html" + (item.anchor ? "#" + item.anchor : "");
        link.id = "result-" + index;
        link.lang = item.lang;
        link.setAttribute("role", "option");
        link.setAttribute("aria-selected", "false");
        const label = document.createElement("strong");
        label.textContent = item.title + (item.anchor ? " › " + item.heading : "");
        const preview = document.createElement("small");
        const offset = Math.max(0, normalize(item.excerpt).indexOf(term) - 32);
        preview.textContent = (offset ? "…" : "") + item.excerpt.slice(offset, offset + 120);
        link.append(label, preview);
        link.addEventListener("click", () => dialog.close());
        return link;
      });
      selected = 0;
      results.replaceChildren(...candidates);
      if (candidates.length) select(0);
      else {
        results.textContent = tr("No matches", "未找到匹配项");
        query.removeAttribute("aria-activedescendant");
      }
    }

    function open() {
      if (byId("drawer")?.open) byId("drawer").close();
      if (!dialog.open) dialog.showModal();
      query.focus();
      query.select();
      render();
    }

    byId("search-toggle").addEventListener("click", open);
    query.addEventListener("input", render);
    query.addEventListener("keydown", event => {
      if (event.isComposing) return;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        select(selected + (event.key === "ArrowDown" ? 1 : -1));
      } else if (event.key === "Enter") {
        event.preventDefault();
        candidates[selected]?.click();
      }
    });
    document.addEventListener("keydown", event => {
      if (event.isComposing) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        open();
      } else if (event.key === "Escape" && dialog.open) {
        event.preventDefault();
        dialog.close();
      }
    });
  }

  document.addEventListener("DOMContentLoaded", () => {
    preferences();
    navigation();
    all(".copy").forEach(copyButton);
    if (location.protocol === "https:" || location.protocol === "http:") {
      for (const link of all("[data-crate]")) {
        link.href = base + "../api/" + link.dataset.crate + "/index.html";
        link.hidden = false;
      }
    }
    if (window.MENEAU_DOCS_INDEX) searchDocs();
    root.dataset.ready = "true";
  });
})();
