const shortcuts=(()=>{
  const defaults={play:'Ctrl+Alt+Space',prev:'Ctrl+Alt+Left',next:'Ctrl+Alt+Right',
    ht:'Ctrl+Alt+1',nm:'Ctrl+Alt+2',dt:'Ctrl+Alt+3',nc:'Ctrl+Alt+4',
    mini:'Ctrl+Alt+M',bar:'Ctrl+Alt+B',full:'Ctrl+Alt+L'}
  const fixed='PageUp PageDown Home End Insert Delete Backspace Escape Tab Enter Space PrintScreen CapsLock NumLock ScrollLock MediaPlayPause MediaStop MediaTrackNext MediaTrackPrevious AudioVolumeUp AudioVolumeDown AudioVolumeMute'.split(' ')
  const codes=Object.fromEntries(fixed.map(key=>[key,key]))
  Object.assign(codes,{
    ArrowLeft:'Left',ArrowRight:'Right',ArrowUp:'Up',ArrowDown:'Down',
    MediaTrackNext:'MediaNextTrack',MediaTrackPrevious:'MediaPreviousTrack',
    AudioVolumeMute:'VolumeMute',AudioVolumeUp:'VolumeUp',AudioVolumeDown:'VolumeDown',
    NumpadDecimal:'numdec',NumpadAdd:'numadd',NumpadSubtract:'numsub',NumpadMultiply:'nummult',NumpadDivide:'numdiv',
    Backquote:'`',Minus:'-',Equal:'=',BracketLeft:'[',BracketRight:']',Backslash:'\\',
    Semicolon:';',Quote:"'",Comma:',',Period:'.',Slash:'/'
  })
  for(let i=0;i<10;i++){codes['Digit'+i]=String(i);codes['Numpad'+i]='num'+i}
  for(const key of 'ABCDEFGHIJKLMNOPQRSTUVWXYZ')codes['Key'+key]=key
  for(let i=1;i<=24;i++)codes['F'+i]='F'+i
  const native=new Set(Object.values(codes))
  const modifier=code=>/^(Control|Shift|Alt|Meta)(Left|Right)$/.test(code)
  function accelerator(e){
    const code=e.code
    if(!code||code==='Unidentified'||modifier(code))return ''
    const key=Object.hasOwn(codes,code)?codes[code]:/^[A-Za-z][A-Za-z0-9]{0,40}$/.test(code)?code:''
    if(!key)return ''
    return [e.ctrlKey&&'Ctrl',e.altKey&&'Alt',e.shiftKey&&'Shift',e.metaKey&&'Super',key].filter(Boolean).join('+')
  }
  // Only documented Electron accelerators may reach globalShortcut.register.
  function valid(key){
    if(typeof key!=='string')return false
    const m=/^(?:Ctrl\+)?(?:Alt\+)?(?:Shift\+)?(?:Super\+)?([^+]+)$/.exec(key)
    return !!m&&native.has(m[1])
  }
  function typing(combo){
    if(!combo||/Ctrl\+|Alt\+|Super\+/.test(combo))return false
    const key=combo.replace(/^Shift\+/,'')
    return key.length===1||key.startsWith('num')||['Tab','Space','Enter','Escape','Backspace','Delete','CapsLock','NumLock','ScrollLock','Insert','Left','Right','Up','Down','Home','End'].includes(key)
  }
  function format(key){
    const names={PageUp:'Page Up',PageDown:'Page Down',Super:'Win',numdec:'Num .',numadd:'Num +',numsub:'Num -',nummult:'Num *',numdiv:'Num /',NumpadEnter:'Num Enter'}
    return key?key.split('+').map(k=>names[k]||k.replace(/^num(\d)$/,'Num $1')).join(' + '):'—'
  }
  return {defaults,valid,accelerator,typing,modifier,format}
})()
if(typeof module!=='undefined')module.exports=shortcuts
