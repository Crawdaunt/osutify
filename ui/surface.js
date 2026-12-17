const surface=(()=>{
  const el=id=>document.getElementById(id)
  const root=document.documentElement
  const audio=document.querySelector('audio')
  const wave=el('wave')
  const style=root.style
  const defaults={taskbar:true,customCursor:true,spin:!matchMedia('(prefers-reduced-motion: reduce)').matches,grain:38,dots:55}
  const prefs={...defaults,...JSON.parse(localStorage.appearance||'{}')}

  // A single, tiled noise layer keeps the grain still and cheap during playback.
  const tile=document.createElement('canvas')
  tile.width=tile.height=192
  const brush=tile.getContext('2d')
  const noise=brush.createImageData(192,192)
  for(let i=0;i<noise.data.length;i+=4){
    const value=Math.random()*255
    noise.data[i]=noise.data[i+1]=noise.data[i+2]=value
    noise.data[i+3]=255
  }
  brush.putImageData(noise,0,0)
  style.setProperty('--paper','url('+tile.toDataURL()+')')

  function appearance(){
    root.classList.toggle('custom',prefs.customCursor)
    root.classList.toggle('spin',prefs.spin)
    style.setProperty('--grain',prefs.grain/860)
    style.setProperty('--dots',prefs.dots/100)
    for(const key of Object.keys(defaults)){
      const control=el(key)
      if(control.type==='range'){
        control.value=prefs[key]
        control.style.setProperty('--progress',control.value+'%')
      }else control.checked=prefs[key]
    }
    localStorage.appearance=JSON.stringify(prefs)
    player.appearance(prefs.taskbar,prefs.customCursor)
  }
  for(const key of Object.keys(defaults)){
    const input=el(key)
    input.oninput=()=>{
      prefs[key]=input.type==='range'?Number(input.value):input.checked
      appearance()
    }
  }
  el('appearance').onclick=()=>el('preferences').showModal()
  el('defaults').onclick=()=>{Object.assign(prefs,defaults);appearance()}
  appearance()

  // Stippled contours around the record, drawn only when the stage changes size.
  const field=el('halftone')
  function dither(){
    const w=field.clientWidth,h=field.clientHeight
    if(!w||!h)return
    field.width=w
    field.height=h
    const ctx=field.getContext('2d')
    for(let y=0;y<h;y+=5)for(let x=0;x<w;x+=5){
      const u=x/w,v=y/h
      const ripple=.08*Math.sin(u*11+v*5)+.055*Math.cos(u*20-v*13)+.03*Math.sin(u*34+v*23)
      const fade=Math.max(0,1-v*1.45)
      const edge=Math.abs(u-.48)*.55
      const level=(.24+edge+ripple-v*.72)*fade
      const random=Math.abs(Math.sin(x*34.7+y*41.11)*8123)%1
      if(level<=0 || random>level*2.7)continue
      const size=level>.47?3:level>.19?2:1
      ctx.fillStyle='rgba(236,227,234,'+Math.min(.86,level*(.65+random))+')'
      ctx.fillRect(x,y,size,size)
    }
  }
  new ResizeObserver(dither).observe(field)
  let viewed
  const isLocalMedia=u=>!!(u&&(u.startsWith('http://127.0.0.1:')||u.startsWith('file:')||u.startsWith('http://wmedia.localhost/')||u.startsWith('wmedia:')))
  el('sleeve').onclick=()=>{
    if(innerWidth<=600){
      if(!el('artModes').hidden)el('artLive').click()
      return
    }
    if(!el('image').naturalWidth)return
    viewed=current
    el('saveCover').hidden=!isLocalMedia(viewed?.cover)||viewed.cover!==el('image').getAttribute('src')
    el('coverStatus').hidden=true
    el('wideCover').src=el('image').src
    el('coverView').showModal()
  }
  el('coverView').onclick=()=>el('coverView').close()
  el('saveCover').onclick=async event=>{
    event.stopPropagation()
    const button=el('saveCover'),status=el('coverStatus')
    button.disabled=true
    status.hidden=true
    try{
      const result=await player.saveCover(viewed.audio,viewed.cover).catch(()=>'error')
      if(result==='cancel')return
      status.textContent=tr(result==='saved'?'Оригинал сохранён':'Не удалось сохранить обложку')
      status.hidden=false
    }finally{button.disabled=false}
  }

  let peaks,operation,decoder
  function draw(){
    const width=wave.clientWidth,height=wave.clientHeight
    if(!width||!height)return
    const ctx=wave.getContext('2d')
    const ratio=window.devicePixelRatio
    if(wave.width!==Math.round(width*ratio)||wave.height!==Math.round(height*ratio)){
      wave.width=Math.round(width*ratio)
      wave.height=Math.round(height*ratio)
    }
    ctx.setTransform(ratio,0,0,ratio,0,0)
    ctx.clearRect(0,0,width,height)
    const progress=Number(el('seek').value)/1000
    const count=Math.floor(width/4)
    if(peaks){
      for(let i=0;i<count;i++){
        const level=peaks[Math.floor(i/count*peaks.length)]
        const size=Math.max(2,Math.round(level*(height-4)))
        ctx.fillStyle=i/count<progress?'#ff7aa9':'#8d8a91'
        ctx.fillRect(Math.floor(i*width/count),Math.round((height-size)/2),2,size)
      }
    }else{
      ctx.fillStyle='#625f65'
      ctx.fillRect(0,height/2-1,width,3)
      ctx.fillStyle='#ff75a5'
      ctx.fillRect(0,height/2-1,width*progress,3)
    }
    ctx.fillStyle='#ff7eac'
    ctx.fillRect(Math.round((width-2)*progress),0,2,height)
  }
  new ResizeObserver(draw).observe(wave)
  function envelope(buffer){
    const channel=buffer.getChannelData(0)
    const result=new Float32Array(1200)
    const stride=Math.max(1,Math.floor(channel.length/result.length))
    let max=.001
    for(let i=0;i<result.length;i++){
      let total=0
      for(let j=i*stride;j<(i+1)*stride;j+=3)total+=channel[j]**2
      result[i]=Math.sqrt(total/stride)
      max=Math.max(max,result[i])
    }
    return result.map(n=>Math.pow(n/max,1.7))
  }
  // Audio decoding is separate from the media element. Debounce full-file fetch & decode
  // by 180 ms so rapid track skipping never competes with <audio> streaming I/O or decode threads.
  let waveTimer
  audio.addEventListener('loadstart',()=>{
    clearTimeout(waveTimer)
    operation?.abort()
    peaks=null
    draw()
  })
  audio.addEventListener('loadedmetadata',()=>{
    if(!isLocalMedia(audio.src)||audio.duration>1200)return
    clearTimeout(waveTimer)
    operation?.abort()
    const targetSrc=audio.src
    waveTimer=setTimeout(async()=>{
      if(audio.src!==targetSrc)return
      operation=new AbortController()
      const {signal}=operation
      try{
        const response=await fetch(targetSrc,{signal})
        if(!response.ok || Number(response.headers.get('content-length'))>33554432){
          await response.body?.cancel()
          return
        }
        const bytes=await response.arrayBuffer()
        if(signal.aborted||audio.src!==targetSrc||bytes.byteLength>33554432)return
        decoder??=new OfflineAudioContext(1,1,8000)
        const buffer=await decoder.decodeAudioData(bytes)
        if(signal.aborted||audio.src!==targetSrc)return
        peaks=envelope(buffer)
        draw()
      }catch(error){
        if(!signal.aborted)console.warn('Waveform unavailable',error.name)
      }
    },180)
  })
  return {draw}
})()
