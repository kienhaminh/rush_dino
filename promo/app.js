const events = [...document.querySelectorAll("#log li")];
const toggle = document.querySelector("#toggle");
const counter = document.querySelector("#count");
const expand = document.querySelector("#expand");
const list = document.querySelector("#events");
function showAll(all) {
  list.classList.toggle("single", !all);
  expand.setAttribute("aria-expanded", String(all));
  expand.textContent = all ? "Back to replay" : "Show all events";
}
expand.hidden = false;
showAll(false);
expand.addEventListener("click", () => {
  stop();
  const all = list.classList.contains("single");
  showAll(all);
  if (!all)
    document.querySelector(".print").scrollIntoView({ block: "nearest" });
});
let index = 0;
let timer;

function select(next) {
  events[index].removeAttribute("aria-current");
  index = (next + events.length) % events.length;
  events[index].setAttribute("aria-current", "step");
  counter.textContent = index + 1 + " / " + events.length;
}

function stop() {
  clearInterval(timer);
  timer = null;
  toggle.textContent = "Play";
}

function play(start) {
  showAll(false);
  stop();
  select(start);
  toggle.textContent = "Pause";
  timer = setInterval(() => {
    select(index + 1);
    if (index === events.length - 1) stop();
  }, 5500);
}

toggle.addEventListener("click", () => {
  if (timer) stop();
  else {
    play(index === events.length - 1 ? 0 : index);
  }
});
for (const [id, step] of [
  ["prev", -1],
  ["next", 1],
]) {
  document.getElementById(id).addEventListener("click", () => {
    stop();
    showAll(false);
    select(index + step);
  });
}
document.querySelector(".play").addEventListener("click", () => play(0));
document.querySelector(".controls").hidden = false;
select(0);
