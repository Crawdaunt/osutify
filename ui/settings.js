(()=>{
  const names={play:'Играть / пауза',prev:'Предыдущий',next:'Следующий',ht:'HT · Half Time',
    nm:'1×',dt:'DT · Double Time',nc:'NC · Nightcore',mini:'Мини-плеер',bar:'Капсула на панели задач',full:'Библиотека'}
  let bindings={...shortcuts.defaults,...JSON.parse(localStorage.keys||'{}')}
  let editing=null,failed=[],revision=0
  $('lang').value=language()
  $('global').checked=localStorage.global!=='false'
  let held='',typing=false,requested={}
  $('globalTyping').checked=localStorage.globalTyping==='true'
  const hint='Нажмите кнопку и любую клавишу. Повторный клик отменяет ввод. × снимает назначение.'
  function eligible(combo){
    return shortcuts.valid(combo)&&(!shortcuts.typing(combo)||$('globalTyping').checked)
  }
  function draw(){
    $('keyList').replaceChildren()
    $('typingRow').hidden=!$('global').checked||!Object.values(bindings).some(shortcuts.typing)
    $('typingWarning').hidden=$('typingRow').hidden||!$('globalTyping').checked
    $('keyHint').textContent=tr(editing?'Нажмите сочетание':failed.length?'Клавиши уже заняты':hint)
    for(const [id,title] of Object.entries(names)){
      const row=tag('div'),button=tag('button',editing===id?'…':shortcuts.format(bindings[id]))
      button.dataset.key=id
      button.classList.toggle('recording',editing===id)
      button.classList.toggle('failed',failed.includes(id))
      button.title=tr(failed.includes(id)?'Клавиши уже заняты':'Нажмите сочетание')
      button.onclick=()=>{
        editing=editing===id?null:id
        apply()
      }
      const clear=tag('button','×','clearKey')
      clear.title=tr('Снять назначение')+' · '+tr(title)
      clear.setAttribute('aria-label',clear.title)
      clear.disabled=!bindings[id]
      clear.onclick=()=>{bindings[id]='';editing=null;apply()}
      const label=tag('span',tr(title))
      if(bindings[id]&&$('global').checked&&(!eligible(bindings[id])||failed.includes(id))){
        label.append(tag('small',tr('В плеере')))
      }
      row.append(label,button,clear)
      $('keyList').append(row)
    }
  }
  async function apply(){
    const token=++revision
    held=''
    localStorage.globalTyping=$('globalTyping').checked
    localStorage.keys=JSON.stringify(bindings)
    localStorage.global=$('global').checked
    draw()
    requested=$('global').checked&&!editing&&!typing?
      Object.fromEntries(Object.entries(bindings).filter(([,key])=>eligible(key))):{}
    const result=await player.setup(language(),requested)
    if(token===revision){
      failed=result
      draw()
      if(failed.length&&!$('preferences').open)toast(tr('Клавиши уже заняты')+' · '+failed.map(id=>bindings[id]).join(', '))
    }
  }
  $('lang').onchange=()=>{
    editing=null
    localStorage.lang=$('lang').value
    setLanguage(localStorage.lang)
    drawDiscord()
    drawUpdate()
    drawSound()
    account.updateMenu()
    themes.translate()
    updateMini()
    tournaments.options()
    sortLibrary()
    caption()
    render(true)
    apply()
  }
  const initial={auto:true,delay:1.6,text:true,position:'bottom-center',opacity:80}
  let mini={...initial}
  try{Object.assign(mini,JSON.parse(localStorage.miniDisplay||'{}'))}catch{}
  function updateMini(){
    $('miniAuto').checked=mini.auto
    $('miniText').checked=mini.text
    $('miniDelay').value=mini.delay
    $('miniOpacity').value=mini.opacity
    $('miniPosition').value=mini.position
    $('miniDelay').disabled=!mini.auto
    $('miniText').disabled=!mini.auto
    $('miniOpacity').disabled=$('miniPosition').disabled=!mini.auto||!mini.text
    $('delayValue').textContent=new Intl.NumberFormat(language(),{style:'unit',unit:'second',unitDisplay:'short',maximumFractionDigits:1}).format(mini.delay)
    $('opacityValue').textContent=mini.opacity+'%'
    $('miniDelay').style.setProperty('--progress',mini.delay*10+'%')
    $('miniOpacity').style.setProperty('--progress',mini.opacity+'%')
    document.documentElement.style.setProperty('--mini-opacity',mini.auto&&mini.text?mini.opacity/100:0)
    document.documentElement.dataset.caption=mini.position
    player.miniDelay(mini.auto?Math.round(mini.delay*1000):-1)
    localStorage.miniDisplay=JSON.stringify(mini)
  }
  for(const field of Object.keys(initial)){
    const input=$('mini'+field[0].toUpperCase()+field.slice(1))
    input.oninput=()=>{
      mini[field]=input.type==='checkbox'?input.checked:input.type==='range'?input.valueAsNumber:input.value
      updateMini()
    }
  }
  $('miniDefaults').onclick=()=>{mini={...initial};updateMini()}
  updateMini()
  const panes=['look','mini','key','update']
  function tab(name){
    for(const id of panes){
      $(id+'Tab').classList.toggle('active',name===id)
      $(id+'Pane').hidden=name!==id
    }
    if(name==='mini'){
      const sample=$('miniSample').firstElementChild
      if(current?.cover)sample.src=current.cover
      else sample.removeAttribute('src')
    }
    if(editing){editing=null;apply()}
  }
  for(const name of panes)$(name+'Tab').onclick=()=>tab(name)
  $('preferences').onclose=()=>tab('look')
  let release,checkState='',timer
  const auto=$('autoUpdates')
  auto.checked=localStorage.autoUpdates!=='false'
  player.updates('version').then(v=>{$('installedVersion').textContent=v}).catch(()=>{})
  function drawUpdate(){
    const show=!!release&&localStorage.dismissedUpdate!==release.revision
    const label=tr(release?.sameVersion?'Доступна новая сборка':'Доступно обновление')
    $('updateLabel').textContent=label
    $('updateNotice').hidden=!show
    $('newVersion').textContent=release?.tag||''
    $('checkUpdate').disabled=checkState==='checking'
    $('updateStatus').textContent=checkState==='checking'?tr('Проверяем обновления…')
      :checkState==='unavailable'?tr('Не удалось проверить обновления. Попробуйте позже.')
      :release?label+' · '+release.tag
      :checkState==='current'?tr('У вас последняя версия'):''
    $('releaseDetails').hidden=!release
    if(!release)return
    const n=release.notes
    const lines=n[language()]||n.en||n.default||n.ru||n.ja||[tr('Подробности на странице релиза.')]
    $('updateNotes').replaceChildren(...lines.map(line=>tag('li',line)))
  }
  function schedule(ms){
    clearTimeout(timer)
    if(auto.checked)timer=setTimeout(()=>check(true),ms)
  }
  async function check(automatic=false){
    if(checkState==='checking')return
    checkState='checking'
    drawUpdate()
    const result=await player.updates('check').catch(()=>null)
    checkState=result?.status||'unavailable'
    if(checkState==='current')release=null
    if(checkState==='available'&&(!automatic||auto.checked))release=result
    drawUpdate()
    schedule(6*60*60*1000)
  }
  auto.onchange=()=>{
    localStorage.autoUpdates=auto.checked
    schedule(0)
  }
  $('checkUpdate').onclick=()=>check()
  $('reviewUpdate').onclick=()=>{tab('update');$('preferences').showModal()}
  $('dismissUpdate').onclick=()=>{localStorage.dismissedUpdate=release.revision;drawUpdate()}
  $('openRelease').onclick=()=>player.updates('open')
  schedule(12000)
  $('globalTyping').oninput=$('global').oninput=()=>{editing=null;apply()}
  $('resetKeys').onclick=()=>{editing=null;$('globalTyping').checked=false;bindings={...shortcuts.defaults};apply()}
  const field=el=>el?.matches?.('input,textarea,select,[contenteditable="true"]')
  function syncTyping(){
    const next=!!document.activeElement?.matches('input:not([type=checkbox],[type=range]),textarea,[contenteditable="true"]')&&document.hasFocus()
    if(next!==typing){typing=next;apply()}
  }
  window.addEventListener('blur',()=>{held='';syncTyping()})
  for(const name of ['focusin','focusout','focus'])window.addEventListener(name,()=>queueMicrotask(syncTyping))
  function assign(combo){
    if(!combo){$('keyHint').textContent=tr('Клавиша недоступна');return}
    if(Object.keys(bindings).some(id=>id!==editing&&bindings[id]===combo)){
      $('keyHint').textContent=tr('Клавиши уже заняты')
      return
    }
    bindings[editing]=combo
    editing=null
    apply()
  }
  function handle(event,combo){
    if(editing){
      event.preventDefault()
      event.stopImmediatePropagation()
      if(!event.repeat)assign(combo)
      return
    }
    if(!combo||field(event.target)||document.querySelector('dialog[open]'))return
    const id=Object.keys(bindings).find(id=>bindings[id]===combo)
    if(!id)return
    event.preventDefault()
    event.stopImmediatePropagation()
    if(event.repeat||(requested[id]&&!failed.includes(id)))return
    if(id==='bar')player.window('toggleBar')
    else if(id==='mini'||id==='full')player.window(id)
    else if(Object.hasOwn(speeds,id))setSpeed(id)
    else $(id).click()
  }
  window.addEventListener('keydown',event=>{
    if(event.isComposing)return
    if(!event.repeat)held=''
    if(shortcuts.modifier(event.code)){
      if(!event.repeat&&[event.ctrlKey,event.shiftKey,event.altKey,event.metaKey].filter(Boolean).length===1)held=event.code
      if(editing)event.preventDefault()
      return
    }
    handle(event,shortcuts.accelerator(event))
  },true)
  window.addEventListener('keyup',event=>{
    const single=held&&held===event.code
    held=''
    if(single)handle(event,event.code)
  },true)
  apply()
})()
