// lull documentation site interactions: theme toggle, mobile navigation,
// code copy buttons, and active section highlighting.
(function () {
  "use strict";

  const root = document.documentElement;
  const themeKey = "lull-docs-theme";

  // ---- Theme ----
  const themeToggle = document.getElementById("themeToggle");

  function applyTheme(theme) {
    root.setAttribute("data-theme", theme);
    if (themeToggle) {
      const next = theme === "dark" ? "light" : "dark";
      themeToggle.setAttribute("aria-label", "Switch to " + next + " theme");
      themeToggle.setAttribute("title", "Switch to " + next + " theme");
    }
  }

  let storedTheme = null;
  try {
    storedTheme = localStorage.getItem(themeKey);
  } catch (err) {
    storedTheme = null;
  }

  if (storedTheme === "light" || storedTheme === "dark") {
    applyTheme(storedTheme);
  } else if (window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches) {
    applyTheme("light");
  } else {
    applyTheme("dark");
  }

  if (themeToggle) {
    themeToggle.addEventListener("click", function () {
      const next = root.getAttribute("data-theme") === "dark" ? "light" : "dark";
      applyTheme(next);
      try {
        localStorage.setItem(themeKey, next);
      } catch (err) {
        // Storage may be unavailable (private browsing); theme still applies.
      }
    });
  }

  // ---- Mobile navigation ----
  const menuToggle = document.getElementById("menuToggle");
  const sidebar = document.getElementById("sidebar");

  function setNavOpen(open) {
    document.body.classList.toggle("nav-open", open);
    if (menuToggle) {
      menuToggle.setAttribute("aria-expanded", String(open));
      menuToggle.setAttribute("aria-label", open ? "Close navigation" : "Open navigation");
    }
  }

  if (menuToggle) {
    menuToggle.addEventListener("click", function () {
      setNavOpen(!document.body.classList.contains("nav-open"));
    });
  }

  if (sidebar) {
    sidebar.addEventListener("click", function (event) {
      if (event.target.closest("a")) {
        setNavOpen(false);
      }
    });
  }

  document.addEventListener("keydown", function (event) {
    if (event.key === "Escape" && document.body.classList.contains("nav-open")) {
      setNavOpen(false);
      if (menuToggle) menuToggle.focus();
    }
  });

  document.addEventListener("click", function (event) {
    if (!document.body.classList.contains("nav-open")) return;
    if (event.target.closest(".sidebar") || event.target.closest("#menuToggle")) return;
    setNavOpen(false);
  });

  // ---- Copy buttons ----
  async function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch (err) {
        // Fall through to the legacy approach.
      }
    }
    const helper = document.createElement("textarea");
    helper.value = text;
    helper.setAttribute("readonly", "");
    helper.style.position = "fixed";
    helper.style.opacity = "0";
    document.body.appendChild(helper);
    helper.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch (err) {
      ok = false;
    }
    helper.remove();
    return ok;
  }

  function bindCopyButton(button, getText) {
    button.addEventListener("click", async function () {
      const ok = await copyText(getText());
      if (ok) {
        button.textContent = "Copied";
        button.classList.add("copied");
        window.setTimeout(function () {
          button.textContent = "Copy";
          button.classList.remove("copied");
        }, 1600);
      } else {
        button.textContent = "Failed";
        window.setTimeout(function () {
          button.textContent = "Copy";
        }, 1600);
      }
    });
  }

  document.querySelectorAll("main pre").forEach(function (pre) {
    if (pre.hasAttribute("data-nocopy") || pre.querySelector("[data-nocopy]")) return;
    const code = pre.querySelector("code") || pre;
    const button = document.createElement("button");
    button.type = "button";
    button.className = "copy-btn";
    button.textContent = "Copy";
    button.setAttribute("aria-label", "Copy code");
    bindCopyButton(button, function () {
      return code.textContent.trimEnd();
    });
    pre.appendChild(button);
  });

  document.querySelectorAll("[data-copy-target]").forEach(function (button) {
    const target = document.getElementById(button.getAttribute("data-copy-target"));
    if (!target) return;
    bindCopyButton(button, function () {
      return target.textContent.trimEnd();
    });
  });

  // ---- Active section highlighting ----
  const navLinks = Array.from(document.querySelectorAll(".sidebar nav a[href^='#']"));
  const sections = navLinks
    .map(function (link) {
      const id = decodeURIComponent(link.getAttribute("href").slice(1));
      return document.getElementById(id);
    })
    .filter(Boolean);

  let activeId = "";

  function setActive(id) {
    if (id === activeId) return;
    activeId = id;
    navLinks.forEach(function (link) {
      const isActive = link.getAttribute("href") === "#" + id;
      link.classList.toggle("active", isActive);
      if (isActive) {
        link.setAttribute("aria-current", "location");
      } else {
        link.removeAttribute("aria-current");
      }
    });
  }

  let ticking = false;
  function updateActive() {
    ticking = false;
    if (!sections.length) return;
    const threshold = window.scrollY + 120;
    let current = sections[0].id;
    for (let i = 0; i < sections.length; i++) {
      if (sections[i].offsetTop <= threshold) {
        current = sections[i].id;
      } else {
        break;
      }
    }
    // If the page is scrolled to the bottom, highlight the last section.
    if (window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 2) {
      current = sections[sections.length - 1].id;
    }
    setActive(current);
  }

  window.addEventListener(
    "scroll",
    function () {
      if (!ticking) {
        ticking = true;
        window.requestAnimationFrame(updateActive);
      }
    },
    { passive: true }
  );
  window.addEventListener("resize", updateActive);
  updateActive();
})();
