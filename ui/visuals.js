const visuals=(()=>{
  let key='',revision=0,scene,handle,drawn=-1,last=0,active=false
  const screenSmall=matchMedia('(max-width:600px)')
  const canvas=document.getElementById('scene'),ctx=canvas.getContext('2d',{alpha:false})
  const video=document.getElementById('mapVideo')
  const textures=new Map(),tints=new Map()
  let pixels=0
  function texture(name,color){
    const src=scene.urls[name]
    if(!src)return
    let image=textures.get(name)
    if(!image){
      image=new Image()
      image.onload=()=>{drawn=-1}
      image.src=src
      textures.set(name,image)
    }
    if(!image.complete||!image.naturalWidth)return
    if(!color||color.every(n=>n===255))return image
    const id=name+':'+color.join(',')
    if(tints.has(id))return tints.get(id)
    const result=document.createElement('canvas')
    result.width=image.width
    result.height=image.height
    const c=result.getContext('2d')
    c.fillStyle='rgb('+color.join(',')+')'
    c.fillRect(0,0,result.width,result.height)
    c.globalCompositeOperation='multiply'
    c.drawImage(image,0,0)
    c.globalCompositeOperation='destination-in'
    c.drawImage(image,0,0)
    pixels+=image.width*image.height
    if(tints.size>512||pixels>12000000){tints.clear();pixels=image.width*image.height}
    tints.set(id,result)
    return result
  }
  function display(on){
    active=on
    $('artStatic').classList.toggle('active',!on)
    $('artLive').classList.toggle('active',on)
    $('artStatic').setAttribute('aria-pressed',String(!on))
    $('artLive').setAttribute('aria-pressed',String(on))
    $('stageView').hidden=!on
    $('art').classList.toggle('animated',on)
    cancelAnimationFrame(handle)
    if(on){drawn=-1;handle=requestAnimationFrame(draw)}
    else video.pause()
  }
  function reset(){
    display(false)
    $('sceneView').close()
    $('flashWarning').close()
    video.removeAttribute('src')
    video.load()
    scene=null
    textures.clear()
    tints.clear()
    pixels=0
  }
  let storyTimer
  function track(t){
    const id=t?.map?t.map+'|'+t.visuals+'|'+t.added:''
    if(key===id)return
    key=id
    const token=++revision
    clearTimeout(storyTimer)
    reset()
    $('artModes').hidden=true
    $('artLive').disabled=false
    if(!id)return
    storyTimer=setTimeout(async()=>{
      if(token!==revision)return
      const exists=await player.story(t.audio,false).catch(()=>false)
      if(token!==revision)return
      $('artModes').hidden=!exists
    },120)
  }
  function fit(img,width,height){
    const scale=Math.max(scene.width/width,480/height)
    ctx.drawImage(img,320-width*scale/2,240-height*scale/2,width*scale,height*scale)
  }
  function draw(now){
    if(!active||!scene)return
    handle=requestAnimationFrame(draw)
    if(document.hidden){video.pause();return}
    const t=audio.currentTime*1000
    if(now-last<1000/(screenSmall.matches?30:60)-1)return
    last=now
    const hasVideo=scene.video&&!video.error&&video.readyState>=1
    const pos=hasVideo?(t-scene.video.offset)/1000:0
    const playing=hasVideo&&pos>=0&&pos<video.duration
    if(playing){
      video.playbackRate=audio.playbackRate
      if(!video.seeking&&Math.abs(video.currentTime-pos)>(audio.paused ? 0.025 : 0.12))video.currentTime=pos
      if(!audio.paused&&video.paused&&!audio.seeking)video.play().catch(()=>{})
    }
    if(!playing||audio.paused||audio.seeking)video.pause()
    if(t===drawn&&!video.seeking)return
    drawn=t
    ctx.setTransform(canvas.width/scene.width,0,0,canvas.height/480,canvas.width/2-320*canvas.width/scene.width,0)
    ctx.fillStyle='#080709'
    ctx.fillRect(-110,0,860,480)
    if(playing&&video.readyState>=2)fit(video,video.videoWidth,video.videoHeight)
    else if(scene.wall){
      const image=texture(scene.wall)
      if(image)fit(image,image.width,image.height)
    }
    for(const s of scene.sprites){
      if(t>=s.start&&t<=s.end)storyboard.paint(ctx,s,t,texture)
      else if(t<s.start&&s.start-t<800)texture(storyboard.frame(s,s.start))
    }
  }
  function unavailable(){
    reset()
    $('artModes').hidden=true
    toast(tr('Сториборд недоступен или формат видео не поддерживается'))
  }
  async function show(){
    if(scene)return display(true)
    const token=revision
    $('artLive').disabled=true
    try{
      const data=await player.story(current.audio,true)
      if(token!==revision)return
      if(!data)return unavailable()
      const parsed=storyboard.parse(data.text)
      const sprites=parsed.sprites.filter(s=>data.urls[storyboard.frame(s,s.start)])
      const clip=data.urls[parsed.video?.name]
      if(!sprites.some(s=>s.end>s.start)&&!clip)return unavailable()
      const wall=sprites.some(s=>s.name===parsed.bg)?null:parsed.bg
      scene={urls:data.urls,sprites,wall,video:clip?parsed.video:null,width:data.wide||clip?854:640}
      canvas.width=scene.width*1.5
      canvas.height=720
      if(clip){
        video.muted=true
        video.onerror=()=>{
          if(token!==revision||!scene)return
          if(!sprites.length)unavailable()
          else scene.video=null
        }
        video.onloadeddata=video.onseeked=()=>{drawn=-1}
        video.src=clip
      }
      if(data.warning)$('flashWarning').showModal()
      else display(true)
    }catch{if(token===revision)unavailable()}
    finally{if(token===revision)$('artLive').disabled=false}
  }
  function init(){
    $('artStatic').title=tr('Обложка')
    $('artLive').title=tr('Сториборд')
    $('artStatic').onclick=()=>display(false)
    $('artLive').onclick=show
    $('showScene').onclick=()=>{$('flashWarning').close();display(true)}
    $('skipScene').onclick=()=>$('flashWarning').close()
    $('flashWarning').onclose=()=>{if(!active&&scene)reset()}
    $('stageView').onclick=()=>{
      if(screenSmall.matches)return display(false)
      $('sceneView').append(canvas)
      $('sceneView').showModal()
    }
    $('sceneView').onclick=()=>$('sceneView').close()
    $('sceneView').onclose=()=>$('stageView').append(canvas)
    screenSmall.onchange=()=>{if(screenSmall.matches)$('sceneView').close()}
    audio.addEventListener('pause',()=>video.pause())
  }
  return {init,track}
})()
