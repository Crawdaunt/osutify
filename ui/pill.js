const $=id=>document.getElementById(id)
const level=$('barLevel')
const cover=$('barCover')
const sound=$('barSound')
let art

function drawVolume(){
  level.style.setProperty('--progress',level.value+'%')
  sound.innerHTML=icon(+level.value?'volume':'silent')
  sound.title=tr('Громкость')+' '+level.value+'% · '+tr(level.hidden?'Показать ползунок':'Скрыть ползунок')
  sound.setAttribute('aria-label',sound.title)
}
sound.onclick=()=>{
  level.hidden=!level.hidden
  $('barMedia').hidden=!level.hidden
  sound.setAttribute('aria-expanded',String(!level.hidden))
  drawVolume()
}
level.oninput=()=>{
  drawVolume()
  capsule.action('volume',Number(level.value))
}
$('pill').onwheel=e=>{
  e.preventDefault()
  level.value=Number(level.value)-Math.sign(e.deltaY)*5
  level.oninput()
}
document.oncontextmenu=e=>{e.preventDefault();capsule.action('menu')}
document.onauxclick=e=>{if(e.button===1)capsule.action('hide')}
for(const id of ['Prev','Play','Next'])$('bar'+id).onclick=()=>capsule.action(id.toLowerCase())
for(const button of document.querySelectorAll('[data-win]'))button.onclick=()=>capsule.action(button.dataset.win)
const glow=$('barGlow')
cover.onerror=()=>{
  cover.removeAttribute('src')
  glow.removeAttribute('src')
}
capsule.listen(state=>{
  if(state.language!==language())setLanguage(state.language)
  document.documentElement.classList.toggle('custom',state.customCursor)
  document.body.classList.toggle('playing',state.playing)
  $('barReturn').title=state.label+' · '+tr('Библиотека')
  $('barMini').title=state.label+' · '+tr('Мини-плеер')
  $('barPlay').innerHTML=icon(state.playing?'pause':'play')
  if(art!==state.cover){
    art=state.cover
    for(const image of [cover,glow]){
      if(art)image.src=art
      else image.removeAttribute('src')
    }
  }
  if(!level.matches(':active'))level.value=state.volume
  drawVolume()
})
