(() => {
  "use strict";
  const $ = (s, el=document) => el.querySelector(s);
  const all = (s, el=document) => [...el.querySelectorAll(s)];
  const zh = document.documentElement.lang.startsWith("zh");
  const t = (a,b) => zh ? a : b;
  const root = document.documentElement;
  const theme = $("[data-theme]");
  theme.onclick = () => {
    root.dataset.scheme = root.dataset.scheme === "dark" ? "light" : "dark";
    try { localStorage.setItem("meneau-04-theme",root.dataset.scheme); } catch {}
  };
  const lang = $("[data-lang]");
  function anchor() { lang.hash = location.hash; }
  anchor();
  addEventListener("hashchange",anchor);
  const menu = $("[data-menu]");
  const chapters = $(".chapters");
  const closeNav = () => {
    $(".mobile").hidden = true;
    menu.setAttribute("aria-expanded",false);
    chapters?.setAttribute("aria-expanded",false);
    $(".versions").open=false;
  };
  menu.onclick=()=>{
    const open = $(".mobile").hidden;
    closeNav();
    $(".mobile").hidden=!open;
    menu.setAttribute("aria-expanded",open);
  };
  if (chapters) chapters.onclick=()=>{
    const open = chapters.getAttribute("aria-expanded")!=="true";
    closeNav();
    chapters.setAttribute("aria-expanded",open);
  };
  document.addEventListener("click",e=>{
    if (!e.target.closest(".versions,.chapters,[data-menu],.mobile,.sidebar")) closeNav();
  });
  const active = $(".sidebar .selected");
  if (active) active.setAttribute("aria-current","page");
  if (active && matchMedia("(min-width: 901px)").matches && active.getBoundingClientRect().bottom > innerHeight - 50)
    $(".sidebar").scrollTop=Math.max(0,active.offsetTop-210);
  const toc = all(".toc a").filter(a=>a.hash!=="#main").map(a=>[a,document.getElementById(a.hash.slice(1))]);
  let previous;
  function track() {
    if (!toc.length) return;
    const current = (toc.findLast(([,h])=>h.getBoundingClientRect().top<=135) || toc[0])[0];
    if (current===previous) return;
    previous?.classList.remove("active");
    current.classList.add("active");
    previous = current;
    const panel = $(".toc");
    if (current.offsetTop < panel.scrollTop || current.offsetTop > panel.scrollTop + panel.clientHeight-42)
      panel.scrollTop = Math.max(0,current.offsetTop-85);
  }
  track();
  addEventListener("scroll",track,{passive:true});
  all("[data-copy]").forEach(button=>button.onclick=async()=>{
    const contents = $("code",button.closest(".code"));
    let copied=false;
    try { await navigator.clipboard.writeText(contents.textContent); copied=true; }
    catch {
      const range=document.createRange();
      range.selectNodeContents(contents);
      const sel=getSelection();
      sel.removeAllRanges();sel.addRange(range);
      try { copied=document.execCommand("copy"); } catch {}
      if (copied) sel.removeAllRanges();
    }
    button.textContent=copied?t("已复制","Copied"):t("已选中，请手动复制","Selected · copy manually");
    setTimeout(()=>button.textContent=t("复制","Copy"),1900);
  });
  all("[data-show]").forEach(b=>b.onclick=()=>{
    all("[data-show]").forEach(n=>n.setAttribute("aria-pressed",n===b));
    all("[data-pane]").forEach(n=>n.hidden=n.dataset.pane!==b.dataset.show);
  });
  all(".demo").forEach(d=>{
    const output = $("output",d);
    const boxes=all("[type=checkbox]",d), slider=$("[type=range]",d);
    let count=0;
    function update() {
      if (boxes.length) {
        const n=boxes.filter(b=>b.checked).length;
        output.textContent=n+" / "+boxes.length;
        $("progress",d).value=n;
      } else output.textContent=slider?slider.value+"%":String(count);
    }
    d.addEventListener("input",update);
    $(".reset",d).onclick=()=>{
      boxes.forEach(b=>b.checked=b.defaultChecked);
      if(slider) slider.value=slider.defaultValue;
      count=0;update();
    };
    const add=$(".add",d);
    if(add) add.onclick=()=>{count++;update();};
    update();
  });
  all(".quiz button").forEach(b=>b.onclick=()=>{
    const section=b.closest(".quiz"), why=$("p",section);
    const right=b.dataset.answer==="1";
    all("button",section).forEach(btn=>btn.setAttribute("aria-pressed",btn===b));
    why.textContent=(right?t("答对了。","Correct. "):t("再想想。","Try again. "))+why.dataset.why;
  });
  const dialog=$("dialog"), query=$("#query"), results=$("#results");
  let index=0;
  const normalize = v=>v.toLowerCase().replace(/[\s.:\-_()]/g,"");
  const entries=window.portalIndex.map(([url,label,group,keywords])=>
    ({url,label,group,name:normalize(label),body:normalize([group,keywords].join(" "))}));
  const synonyms = [
    ["button","按钮"],["slider","滑杆","滑块"],["input","输入框","textfield"],["checkbox","复选框"],
    ["IME","输入法"],["menu","菜单"],["table","表格","grid"],["timer","定时","订阅","subscription"],
    ["dock","停靠"],["a11y","无障碍","accessibility"],["tree","树形"],["window","窗口"],
    ["theme","主题"],["wrapped","换行"],["viewbuilder","构建器"],["install","安装"]
  ].map(group=>group.map(normalize));
  function search(){
    const q=normalize(query.value.trim().replace(/^meneau::/i,"").replace(/^ui[.]/i,"WidgetExt::"));
    const terms = synonyms.find(group=>group.includes(q)) || [];
    const matches = entries.map(e=>{
      let score = !q ? (e.group===t("指南","Guide")?5:0) :
        e.name===q?100:e.name.endsWith(q)?84:e.name.startsWith(q)?79:e.name.includes(q)?60:
        terms.some(s=>e.name===s)?55:e.body.includes(q)?32:terms.some(s=>e.name.includes(s))?20:0;
      return {e,score};
    }).filter(x=>x.score).sort((a,b)=>b.score-a.score);
    results.replaceChildren();
    index=0;
    const n=q?50:6;
    $("#count").textContent=q?(matches.length?t("匹配 ","Matches · ")+matches.length+(matches.length>n?t(" · 显示前 50 条"," · top 50"):""):t("没有找到结果。试试控件名或方法名。","No results. Try a type or method.")):t("从这里开始","Start here");
    matches.slice(0,n).forEach(({e},i)=>{
      const a=document.createElement("a"), small=document.createElement("small");
      a.href=e.url;a.textContent=e.label;small.textContent=e.group;
      a.append(small);a.onclick=()=>dialog.close();a.classList.toggle("chosen",i===0);results.append(a);
    });
    results.scrollTop=0;
  }
  query.addEventListener("input",search);
  const open=()=>{closeNav();dialog.showModal();query.value="";search();query.focus();};
  $("[data-search]").onclick=open;
  $("[data-close]").onclick=()=>dialog.close();
  dialog.addEventListener("click",e=>{if(e.target===dialog)dialog.close();});
  document.addEventListener("keydown",e=>{
    if (e.key==="Escape") {
      closeNav();
      if(dialog.open) {
        e.preventDefault();
        dialog.close();
      }
      return;
    }
    if (!dialog.open && (((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==="k")||
        (e.key==="/" && !e.target.closest("input,textarea")))) {
      e.preventDefault();open();return;
    }
    if(!dialog.open||!results.children.length)return;
    if(e.key==="Enter"&&e.target===query){e.preventDefault();results.children[index].click();}
    if(!["ArrowDown","ArrowUp"].includes(e.key))return;
    e.preventDefault();
    const items=results.children;
    items[index].classList.remove("chosen");
    index=(index+(e.key==="ArrowDown"?1:-1)+items.length)%items.length;
    items[index].classList.add("chosen");items[index].scrollIntoView({block:"nearest"});
    query.focus({preventScroll:true});
  });
  if (navigator.platform.includes("Mac")) $("kbd").textContent="⌘ K";
})();

(() => {
  const lab = document.querySelector("[data-lab]");
  if (!lab) return;
  const field = name => lab.querySelector('[name="'+name+'"]');
  const preview = lab.querySelector(".try-button");
  const button = lab.querySelector(".code code");
  const file = lab.querySelector("template").content.textContent;
  const output = lab.querySelector("output");
  let count = 0;
  preview.onclick = () => { output.textContent = String(++count); };
  function render() {
    const mode = field("variant").value;
    const height = field("height").value;
    const pad = field("padding").value;
    const rounded = field("pill").checked;
    const disabled = field("disabled").checked;
    const icon = field("icon").checked;
    preview.className = "try-button " + mode;
    preview.style.height = height + "px";
    preview.style.paddingInline = pad + "px";
    preview.style.borderRadius = rounded ? "100px" : "6px";
    preview.disabled = disabled;
    preview.textContent = icon ? "＋ Add" : "Add";
    const lines = ['ui.button("Add")',icon && ".icon(Icon::Add)",
                   ".height("+height+")",".padding_x("+pad+")",
                   rounded ? ".rounded_full()" : ".rounded(6)",
                   mode !== "standard" && "."+mode+"()",
                   disabled && ".disabled(true)",".on_click(Action::Add)"].filter(Boolean);
    const full = field("full").checked;
    button.textContent = full ? file.replace("__BUTTON__", lines.join("\n                ")) : lines.join("\n    ");
    lab.querySelector(".code div span").textContent = full ? "hello.rs" : "Rust";
  }
  lab.addEventListener("input",render);
  lab.querySelector(".restore").onclick = () => {
    lab.querySelectorAll("input").forEach(input => input.checked=input.defaultChecked);
    lab.querySelectorAll("select").forEach(select => select.value=select.dataset.start);
    count=0;
    output.textContent="0";
    render();
  };
  render();
})();

(() => {
  const query = document.getElementById("control-query");
  if (!query) return;
  const buttons = [...document.querySelectorAll("[data-group]")];
  const sections = [...document.querySelectorAll(".control-group")];
  const empty = document.querySelector(".control-empty");
  const normalize = value => value.toLowerCase().replace(/^ui\./,"").replace(/[\s_-]/g,"");
  let category = "all";
  function update() {
    const term = normalize(query.value.trim());
    let total = 0;
    for (const button of buttons) {
      button.setAttribute("aria-pressed",button.dataset.group === category);
    }
    for (const section of sections) {
      const visible = category === "all" || category === section.id;
      let count = 0;
      for (const card of section.querySelectorAll(".control-card")) {
        card.hidden = !visible || !normalize(card.dataset.terms).includes(term);
        if (!card.hidden) count++;
      }
      section.hidden = count === 0;
      section.querySelector("small").textContent = count;
      total += count;
    }
    empty.hidden = total > 0;
  }
  for (const b of buttons) b.onclick = () => {
    category = b.dataset.group;
    update();
  };
  query.oninput = update;
  query.onkeydown = event => {
    if (event.key === "Enter") {
      document.querySelector(".control-card:not([hidden])")?.click();
    }
  };
  empty.querySelector("button").onclick = () => {
    query.value = "";
    category = "all";
    update();
    query.focus();
  };
  // Keep deep links from the previous guide-based control finder working.
  if (/^#s[1-7]$/.test(location.hash)) {
    const guide = document.querySelector(".control-gallery footer a");
    location.replace(guide.href+location.hash);
    return;
  }
  update();
})();
