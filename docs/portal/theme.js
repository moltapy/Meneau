(() => {
  let dark = matchMedia("(prefers-color-scheme: dark)").matches;
  try {
    const saved = localStorage.getItem("meneau-04-theme");
    if (saved) dark = saved === "dark";
  } catch {}
  document.documentElement.dataset.scheme = dark ? "dark" : "light";
})();
