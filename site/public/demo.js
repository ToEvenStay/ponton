// Démo : déplace le panneau autour du Dock et fait semblant de jouer trois morceaux.
const english = document.documentElement.lang === "en";
const tracks = [
	{ title: english ? "High Tide" : "Marée haute", artist: english ? "The Moorings" : "Les Amarres", length: 214, cover: "a" },
	{ title: english ? "Calm Water" : "Eau calme", artist: english ? "North Quay" : "Quai Nord", length: 187, cover: "b" },
	{ title: english ? "The Lighthouse" : "Le Phare", artist: english ? "Wet Sails" : "Voiles mouillées", length: 242, cover: "c" },
];

const demo = document.querySelector(".demo");
const menu = demo.querySelector(".menu");
const shore = demo.querySelector(".shore");
const ponton = demo.querySelector(".ponton");
const dock = demo.querySelector(".dock");
const toggle = demo.querySelector(".toggle");
const progress = demo.querySelector(".progress");
const volume = demo.querySelector(".volume");
const like = demo.querySelector(".like");
let current = 0;
let playing = false;

// Même calcul que l'app : l'espace libre d'un côté du Dock, puis la place choisie dedans.
function moor() {
	const side = menu.elements.side.value;
	const anchor = menu.elements.anchor.value;
	const [inset, gap] = [8, 8];
	const start = side === "left" ? inset : dock.offsetLeft + dock.offsetWidth + gap;
	const end = side === "left" ? dock.offsetLeft - gap : shore.clientWidth - inset;
	const room = end - start;
	// Du plus complet au plus simple, jusqu'à ce que cela tienne.
	for (const size of ["full", "medium", "small", "tiny"]) {
		ponton.dataset.size = size;
		if (ponton.offsetWidth <= room) break;
	}
	const spare = Math.max(0, room - ponton.offsetWidth);
	const nearDock = side === "left" ? spare : 0;
	const shift = { dock: nearDock, middle: spare / 2, edge: spare - nearDock }[anchor];
	ponton.style.transform = `translateX(${Math.round(start + shift)}px)`;
}

const fill = (range) => range.style.setProperty("--part", `${(range.value / range.max) * 100}%`);

function show() {
	const track = tracks[current];
	ponton.querySelector("b").textContent = track.title;
	ponton.querySelector(".track span").textContent = track.artist;
	ponton.querySelector(".cover use").setAttribute("href", `#cover-${track.cover}`);
	like.setAttribute("aria-pressed", Boolean(track.liked));
	like.querySelector("use").setAttribute("href", track.liked ? "#check" : "#plus");
	progress.max = track.length;
	fill(progress);
	toggle.querySelector("use").setAttribute("href", playing ? "#pause" : "#play");
	toggle.setAttribute("aria-label", playing ? toggle.dataset.pause : toggle.dataset.play);
}

function step(by) {
	current = (current + by + tracks.length) % tracks.length;
	progress.value = 0;
	show();
}

menu.addEventListener("change", moor);
for (const button of ponton.querySelectorAll("[data-step]")) {
	button.addEventListener("click", () => {
		playing = true;
		step(Number(button.dataset.step));
	});
}
toggle.addEventListener("click", () => {
	playing = !playing;
	show();
});
like.addEventListener("click", () => {
	tracks[current].liked = !tracks[current].liked;
	show();
});
for (const range of [progress, volume]) range.addEventListener("input", () => fill(range));
ponton.addEventListener(
	"wheel",
	(event) => {
		event.preventDefault();
		volume.value = Number(volume.value) - event.deltaY * 0.2;
		fill(volume);
	},
	{ passive: false },
);
setInterval(() => {
	if (!playing) return;
	progress.value = Number(progress.value) + 1;
	if (progress.value === progress.max) step(1);
	fill(progress);
}, 1000);

show();
fill(volume);
moor();
document.fonts.ready.then(moor);
new ResizeObserver(moor).observe(shore);
// Le premier placement ne doit pas glisser.
requestAnimationFrame(() => requestAnimationFrame(() => ponton.classList.add("afloat")));

const copy = document.querySelector(".copy");
copy.addEventListener("click", async () => {
	const label = copy.textContent;
	const pre = document.getElementById("command");
	try {
		await navigator.clipboard.writeText(pre.textContent);
		copy.textContent = copy.dataset.done;
		setTimeout(() => (copy.textContent = label), 1800);
	} catch {
		getSelection().selectAllChildren(pre);
	}
});
