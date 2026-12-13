/** Runs before first paint: sets data-theme (the stored choice, else the system setting, followed live) and marks
    that scripts run, so content waiting to fade in is hidden only when something will show it. */
export const THEME_SCRIPT = `(function(){var d=document.documentElement;d.classList.add("js");try{var m=matchMedia("(prefers-color-scheme: dark)");var pick=function(){var s=localStorage.getItem("theme");d.dataset.theme=s==="dark"||s==="light"?s:m.matches?"dark":"light"};pick();m.addEventListener("change",pick)}catch(e){d.dataset.theme="light"}})()`;
