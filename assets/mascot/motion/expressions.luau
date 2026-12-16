-- Each head has its own 314-unit local coordinate system. The artboard places
-- those rigs on a pitch of 384 units and can isolate a single one on demand.
type Profile = {
    name: string, left: number, right: number,
    period: number, lean: number, lift: number, gesture: string,
}
local function profile(name: string, left: number, right: number,
    period: number, lean: number, lift: number, gesture: string): Profile
    return { name=name, left=left, right=right,
        period=period, lean=lean, lift=lift, gesture=gesture }
end

local cast = {
    profile("rex", 166,166, 3.8,  1.00, 15, "spring"),
    profile("stegosaurus", 175.5,175.5, 4.6, -0.90,  9, "rock"),
    profile("ankylosaurus", 191,191, 5.1,  0.52,  8, "nod"),
    profile("brachiosaurus", 158,158, 5.6, -1.20, 12, "reach"),
    profile("triceratops", 196,196, 4.9,  0.72,  9, "nod"),
    profile("carnotaurus", 151,151, 3.3, -0.76, 17, "spring"),
    profile("velociraptor", 178,178, 2.9, -1.23, 10, "dart"),
    profile("parasaurolophus", 179,179, 4.2,  1.12, 13, "rock"),
    profile("spinosaurus", 172,172, 3.5,  0.93, 13, "dart"),
    profile("dilophosaurus", 174,174, 3.1, -1.03, 15, "rock"),
    profile("pachycephalosaurus", 170.5,170.5, 4.7, -0.57, 12, "nod"),
    profile("styracosaurus", 175,175, 5.2,  0.86,  8, "rock"),
    profile("oviraptor", 170,170, 3.6,  1.16, 14, "spring"),
    profile("amargasaurus", 157,157, 6.0,  0.89, 10, "reach"),
    profile("therizinosaurus", 188,188, 4.1,  0.71,  8, "dart"),
    profile("corythosaurus", 165,165, 4.4, -1.10, 11, "reach"),
}

-- X coordinates of both eyes, eyelid radius, lip centre and half-width.
local anchors = {
    {98.2, 215.8, 30.5, 157, 232, 48}, -- rex
    {96, 218, 29.6, 157, 242, 35}, -- stegosaurus
    {96, 218, 23.5, 157, 235, 37}, -- ankylosaurus
    {105, 209, 25.3, 157, 246, 38}, -- brachiosaurus
    {105.5, 208.5, 28.5, 157, 259, 27}, -- triceratops
    {98, 216, 30, 157, 217, 55}, -- carnotaurus
    {98, 216, 27, 157, 245, 53}, -- velociraptor
    {100, 214, 26, 159, 235, 39}, -- parasaurolophus
    {103, 211, 27.2, 157, 246, 52}, -- spinosaurus
    {94, 220, 29.5, 157, 244, 46}, -- dilophosaurus
    {98, 216, 29.5, 157, 238, 36}, -- pachycephalosaurus
    {103.5, 210.5, 26.2, 157, 237, 26}, -- styracosaurus
    {98, 216, 33, 158, 229, 40}, -- oviraptor
    {96, 218, 28, 157, 263, 45}, -- amargasaurus
    {101, 213, 30.5, 157, 242, 36}, -- therizinosaurus
    {100, 214, 27, 160, 228, 40}, -- corythosaurus
}
-- Amount the upper edge recedes towards the corners, in portrait space.
local lipRise = {9,17,9,15,14,2,16,7,13,13,12,14,12,16,18,6}
-- Upright mouth opening retained when concentrating. The values keep the
-- same curve on all layers of a bill, including the teeth and tongue.
local studySmile = {0.88,0.73,0.83,0.0,0.84,0.91,0.75,0.67,0.86,0.78,0.76,0.72,0.78,0.0,0.62,0.83}
local thoughtSmile = {0.75,0.67,0,0,0.80,0.90,0.61,0.61,0.85,0.68,0,0.77,0,0,0.64,0}
local waitingGaze = {1,0,-1,-1,1,1,1,1,1,1,0,-0.3,1,1,1,1}
-- A tapered bill closes behind the tip. Hinge and tip have different
-- heights so vertical compression cannot detach the sides of the opening.
local hingeY = {225,215,224,222,238,212,218,231,219,224,213,216,210,229,220,222}
local beakTip = {0,245,0,0,265,0,0,0,0,0,0,242,0,0,252,0}
local worryDepth = {23,20,18,21,16,26,20,20,24,20,19,17,21,0,19,20}

type Face = {
    head: NodeData, eyeL: NodeData, eyeR: NodeData, lookL: NodeData, lookR: NodeData,
    browL: NodeData, browR: NodeData, jaw: NodeData, smile: NodeData, crest: NodeData?,
    x: number, y: number, id: number, profile: Profile, lidL: number, lidR: number,
    seal: number, arch: number,
}

type Rig = {
    vm: ViewModel?, species: Property<number>?, state: Property<number>?, still: Property<boolean>?,
    faces: {Face}, elapsed: number, since: number, gestureTime: number, blockedTime: number, active: number, selected: number, weights: {number}, source: {number},
    brush: Paint, path: Path,
}

local function init(self: Rig, context: Context): boolean
    local vm = context:viewModel()
    local board = context:artboard()
    if not vm or not board then return true end
    self.vm = vm
    self.species = vm:getNumber("species")
    self.state = vm:getNumber("state")
    self.still = vm:getBoolean("still")
    local function wake() context:markNeedsUpdate() end
    if self.species then self.species:addListener(wake) end
    if self.state then self.state:addListener(wake) end
    if self.still then self.still:addListener(wake) end
    local function need(key: string): NodeData
        return assert(board:node(key), "Missing portrait part: " .. key)
    end
    for i, p in cast do
        local n = p.name .. "-"
        self.faces[i] = {
            head=need(p.name), eyeL=need(n.."eyeL"), eyeR=need(n.."eyeR"),
            lookL=need(n.."lookL"), lookR=need(n.."lookR"), jaw=need(n.."jaw"), smile=need(n.."smile"),
            browL=need(n.."browL"), browR=need(n.."browR"), crest=board:node(n.."crest"),
            x=((i-1)%4)*384, y=math.floor((i-1)/4)*384, id=i, profile=p,
            lidL=0, lidR=0, seal=0, arch=0,
        }
    end
    return true
end

-- Smooth ramps have zero speed at both ends. Blink descent is faster than recovery.
local function ease(t: number): number
    local u = math.clamp(t, 0, 1)
    return u*u*(3-2*u)
end
local function beat(t: number, start: number, peak: number, stop: number): number
    return ease((t-start)/(peak-start))*ease((stop-t)/(stop-peak))
end

local function place(n: NodeData, x: number, y: number, dx: number, dy: number,
    angle: number, sx: number, sy: number)
    local c,s = math.cos(angle),math.sin(angle)
    n.scaleX, n.scaleY, n.rotation = sx, sy, angle
    n.x = x+dx-c*sx*x+s*sy*y
    n.y = y+dy-s*sx*x-c*sy*y
end

-- Turn a nearly closed eye into one continuous ink stroke. Never paint
-- both the iris and the arched lid on the same tick.
local function inkLid(blink: number): number
    if blink < 0.666 then return 0 end
    return 0.56+0.44*ease((blink-0.666)/0.165)
end

local function lid(eye: NodeData, gaze: NodeData, pivot: number, blink: number, gx: number, gy: number)
    local open = math.max(0.0001, 1-1.36*blink)
    eye.scaleY = open
    eye.y = if inkLid(blink)>0 then -5000 else pivot*(1-open)+blink*2
    -- The lid closes over a round iris. Its own mask belongs to the lid.
    gaze.x = gx
    local iris = 1/math.max(open,0.14)
    gaze.scaleY = iris
    gaze.y = pivot*(1-iris)+gy
end

local function pose(f: Face, t: number, since: number, blockedTime: number, mix: {number}, single: boolean, still: boolean)
    local p, i = f.profile, f.id
    local side = if p.lean < 0 then -1 else 1
    -- Independent natural periods for a single portrait. For the gallery,
    -- an integer number of idle cycles meets the start of a 16-second reel.
    local period = if single then p.period else 16/math.round(16/p.period)
    local phase = t/period + i*0.376
    local a = phase*2*math.pi
    local wave = math.sin(a)
    local think, read, write, wait, block, done, hello =
        mix[2], mix[3], mix[4], mix[5], mix[6], mix[7], mix[8]
    local k = if single then 4 else 1
    local cx, cy = f.x+192, f.y+192
    local seconds = if still then (if hello>0 then 0.49 else 0.426)*(p.period/4.1)^0.56+(i%4)*0.034 else since
    local alive = if still then 0 else 1
    local targetX = if single then 768 else cx
    local targetY = if single then 768 else cy
    local glance = (ease((phase%1-0.44)/0.039)-ease((phase%1-0.59)/0.06))*alive
    local interval = p.period*0.8+0.63
    if not single then interval = 16/math.round(16/interval) end
    local blinkT = (t+i*0.813+(if i==5 or i==15 then 0.55 else 0))%interval
    local blink = beat(blinkT,0.1,0.18,0.31)*alive
    if p.gesture == "dart" or i == 1 then blink += beat(blinkT,0.38,0.456,0.567)*alive end

    local scan = (t+0.127*i)%1.53
    local track = ease(scan/1.26)-ease((scan-1.29)/0.24)
    local pen = math.sin(10.4*t+i)
    local searching = math.sin(a*0.79+0.61)
    local bob = math.sin(a-0.51)
    local dx = 1.35*wave*alive
    local dy = 2.8*bob*alive
    local angle = 0.018*p.lean*wave*alive
    local squash = 0.009*bob*alive
    local gx = 5.4*glance*side*mix[1]
    local gy = -1.1*glance
    local brows = 0.9*wave*alive
    local arch = 0
    local wink = 0
    local concentrating = mix[9]
    local focus = studySmile[i]
    local seal = math.clamp(think*(1-thoughtSmile[i])+read*(1-focus)+write*(1-0.86*focus)
        +wait+block+concentrating,0,1)
    local smile = math.clamp(1-seal/0.94,0,1)
    local lag = 0

    -- The same thought can be a double take, chin tuck or a long look up.
    local tilt = 0.137*p.lean
    local ask = 1
    if p.gesture == "dart" then
        ask = 1-1.7*(ease((phase%1-0.39)/0.07)-ease((phase%1-0.73)/0.11))
    elseif p.gesture == "rock" then
        ask = 0.42+0.86*searching
        lag = -0.023*math.sin(a-0.4)
    elseif p.gesture == "nod" then
        dy += think*(4+4*math.cos(2*a))
        tilt *= 0.44
    elseif p.gesture == "reach" then
        dy -= think*(6+4*searching)
        dx += think*6*wave
    else
        ask = 0.86+0.26*math.sin(a*1.7)
    end
    angle += think*tilt*ask
    gx += think*(if i==10 or i==8 or i==15 then -1 else 1)*(7.8+1.9*ask)
    gy -= think*8.4
    arch += think*5.6*side

    -- Read along a line, then return. Writing follows shorter strokes.
    gx += read*(track*13-6.5)+write*(3.2*pen+2.6)
    gy += 12.6*(read+write)+write*1.4*math.cos(t*13.6)
    dx += read*3*(track-0.5)
    dy += 4.1*read + write*(5.4+1.9*math.sin(10.4*t+i-0.6))
    angle += read*(track-0.5)*0.068+write*(0.052*p.lean+0.023*pen)
    brows += 3.2*(read+write)

    local shake = if still then 0 else math.sin(14*blockedTime)*math.exp(-2.7*blockedTime)*ease((block-0.6)/0.4)
    angle += wait*p.lean*(0.052+0.024*wave) + block*0.085*shake
    dx += block*25*shake
    dy += block*5.6
    gy -= block*6.5+wait*(7.3+1.9*wave)
    gx += wait*waitingGaze[i]*(11+2.8*wave)+block*side*5.5
    blink += wait*(1-blink)*(if i==4 or i==6 then 0.23 else 0.035)
    brows += block*3.3 - wait*3.5
    arch += wait*3.6

    -- A single reaction, including anticipation and a smaller settling beat.
    local u = math.max(0,seconds - (i%4)*0.034) * (4.1/p.period)^0.56
    local prep = beat(u,0,0.17,0.32)
    local up = beat(u,0.17,0.42,0.70)
    local settle = beat(u,0.45,0.70,0.96)
    local rebound = beat(u,0.71,0.89,1.19)
    local cheer = up + rebound*0.24
    local action = hello+done
    if p.gesture == "nod" then
        dy += done*(10*beat(u,0.38,0.60,0.82)+4*beat(u,0.83,0.96,1.13))
        angle -= done*p.lean*0.097*up
    elseif p.gesture == "spring" then
        dy -= done*p.lift*0.51*rebound
        angle += done*p.lean*0.14*(up-settle*0.55)
    elseif p.gesture == "dart" then
        dx += done*side*13*(up-prep*0.52)
        wink = done*beat(u,0.21,0.445,0.83)
    elseif p.gesture == "rock" then
        angle += done*p.lean*(up-settle*0.72+rebound*0.28)*0.211
    else
        dy -= done*4*beat(u,0.18,0.56,1.11)
        angle += done*p.lean*0.134*beat(u,0.16,0.59,1.18)
    end
    dy += action*(6*prep-p.lift*cheer+4.5*settle)
    angle += hello*p.lean*(0.17*up-0.115*settle+0.046*rebound)
    squash += action*(0.038*prep-0.027*up+0.027*settle-0.008*rebound)
    brows -= action*(5.1*cheer-2*prep)
    wink += hello*beat(u,0.36,0.49,0.68)
    blink *= 1 - action*beat(u,0.05,0.27,1.05)
    if p.gesture ~= "dart" then blink = math.max(blink,done*beat(u,0.21,0.424,0.86)) end
    smile += action*(0.068*up-0.09*prep)
    local work = read + write
    local room = 1.116 - (if i==6 or i==12 or i==5 then 0.21 else 0.152)*think - 0.091*work - 0.059*action
    local offset = if i==8 or i==10 or i==15 then 15 else -15
    place(f.head,157,157,targetX-157+k*(dx+offset*think),targetY-157+k*(dy+23*think-17*work),angle,
        k*room*(1+squash*0.66), k*room*(1-squash))
    local crest = f.crest
    if crest and (i==1 or i==7 or i==8 or i==10 or i==15) then
        place(crest,157,116,0,0,lag*think+0.044*p.lean*action*(settle-up),1,1)
    end
    -- Eyes lead the turn. The jaw follows the direction of the pupils by
    -- only a few units so it remains seated on top of the lower cheek.
    gy += concentrating*5.7
    gx += concentrating*3.2*math.sin(a*1.9)
    local focused = math.min(1,concentrating+write*0.8+read*0.25)
    local tiltBrow = 0.36*focused - block*0.61 - 0.26*think - 0.19*wait
    local lookX = gx*(if i==7 or i==15 then 0.60 else 0.88)
    local lookY = gy*(if i==7 or i==15 then 0.56 else 1)
    blink += (1-blink)*0.095*focused
    local closing = math.max(blink,wink)
    f.lidL = inkLid(blink)
    f.lidR = inkLid(closing)
    local pointed = beakTip[i] > 0
    f.seal = ease((seal-(if pointed then 0.49 else 0.76))/(if pointed then 0.25 else 0.16))
    f.arch = math.min(1,done+hello)
    lid(f.eyeL,f.lookL,p.left,blink,lookX,lookY)
    lid(f.eyeR,f.lookR,p.right,closing,lookX,lookY)
    local startX = anchors[i][1]
    local y = p.left-48
    local by = brows*0.75 + 2*focused - block*6 - wait*2.2
    place(f.browL,startX,y,0,by+arch+3*blink,tiltBrow+think*0.16*side,1,1)
    place(f.browR,314-startX,y,0,by-arch+3*closing,-tiltBrow+think*0.16*side,1,1)
    f.jaw.x, f.jaw.y = lookX*0.30, lookY*0.18+bob*alive
    local aperture = if seal >= 0.94 then 0.001 else math.max(0.001,smile)
    if pointed then
        local minimum = (beakTip[i]-hingeY[i])/(if i==2 or i==15 then 60 else 51)
        aperture = minimum+(1-minimum)*aperture-0.12*f.seal
        if seal >= 0.74 then aperture = 0 end
    end
    f.smile.scaleY = math.max(0.001,aperture)
    f.smile.y = if aperture < 0.01 then -5000 else hingeY[i]*(1-aperture)
end

local function advance(self: Rig, seconds: number): boolean
    if not self.species or not self.state or not self.still then return false end
    local chosen = math.clamp(math.round(self.species.value),0,#cast)
    local state = math.clamp(math.round(self.state.value),0,8)
    local still = self.still.value
    if self.active ~= state then
        for i=1,9 do self.source[i] = self.weights[i] end
        if state==5 then self.blockedTime = 0 end
        if state>=6 then self.gestureTime = 0 end
        self.active = state
        self.since = 0
    end
    local initial = self.selected == -1
    self.since += seconds
    self.gestureTime += seconds
    self.blockedTime += seconds
    if not still then self.elapsed += seconds end
    -- Preserve the current mix on interruption. Ease in as well as out so
    -- changing states never applies a large fraction of a turn in one frame.
    local duration = if state == 1 or state == 2 then 0.43 else 0.32
    local blend = if still or initial then 1 else ease(self.since/duration)
    if still or initial then self.since = math.max(self.since, duration) end
    for i = 1,9 do
        local goal = if i == state+1 then 1 else 0
        self.weights[i] = self.source[i]*(1-blend)+goal*blend
    end
    for i,f in self.faces do
        if chosen == 0 or i == chosen then
            pose(f, if still then 0 else self.elapsed, self.gestureTime, self.blockedTime, self.weights, chosen ~= 0, still)
        elseif chosen ~= self.selected then
            f.head.scaleX, f.head.scaleY = 0.001,0.001
            f.head.x = -4000
        end
    end
    self.selected = chosen
    return not still
end

local point = Vector.xy
local ink = Color.rgb(43,32,73)
local warm = Color.rgb(255,184,54)
local paper = Color.rgb(255,250,228)
local blue = Color.rgb(61,91,185)
local white = Color.rgb(255,255,255)

local function fill(r: Rig, renderer: Renderer, color: Color)
    r.brush.style = "fill"
    r.brush.color = color
    renderer:drawPath(r.path,r.brush)
end
local function stroke(r: Rig, renderer: Renderer, color: Color, width: number)
    r.brush.style = "stroke"
    r.brush.color, r.brush.thickness = color, width
    renderer:drawPath(r.path,r.brush)
end
local function disk(r: Rig, renderer: Renderer, x: number, y: number, radius: number, color: Color)
    local p = r.path
    local v = radius*0.5523
    p:reset()
    p:moveTo(point(x+radius,y))
    p:cubicTo(point(x+radius,y+v),point(x+v,y+radius),point(x,y+radius))
    p:cubicTo(point(x-v,y+radius),point(x-radius,y+v),point(x-radius,y))
    p:cubicTo(point(x-radius,y-v),point(x-v,y-radius),point(x,y-radius))
    p:cubicTo(point(x+v,y-radius),point(x+radius,y-v),point(x+radius,y))
    p:close()
    fill(r,renderer,color)
end


local function details(r: Rig, renderer: Renderer, f: Face)
    local a = anchors[f.id]
    local p = r.path
    renderer:save()
    renderer:transform(f.head.worldTransform)

    for side = 1,2 do
        local closed = if side == 1 then f.lidL else f.lidR
        if closed > 0.015 then
            local y = if side == 1 then f.profile.left else f.profile.right
            local x, w = a[side], a[3]*0.87
            p:reset()
            p:moveTo(point(x-w,y+4))
            local bend = f.arch * ease((closed-0.56)/0.44)
            p:cubicTo(point(x-0.38*w,y+5-18*bend),point(x+0.36*w,y+5-18*bend),point(x+w,y+4))
            stroke(r,renderer,ink,closed*7.6)
        end
    end
    if f.seal > 0.01 then
        local x,y = a[4]+f.jaw.x,a[5]+f.jaw.y
        local express = ease((f.seal-0.15)/0.85)
        local worry = r.weights[6]*express
        local wonder = if thoughtSmile[f.id]==0 then r.weights[2]*express else 0
        local w = a[6]*(0.89-0.23*worry)*(1-wonder)+10.2*wonder
        local tip = beakTip[f.id]
        if tip > 0 then
            y = tip+f.jaw.y
            -- Each keratin rim has a different angle. Short paired corner
            -- strokes leave the pointed center of the beak untouched.
            if worry < 0.02 then
                local width = if f.id==2 then 38 elseif f.id==15 then 29 else 26
                local rise = if f.id==2 then 21 elseif f.id==5 then 17 else 20
                for index=1,2 do
                    local side = if index==1 then -1 else 1
                    p:reset()
                    p:moveTo(point(x+side*width,y-rise))
                    p:cubicTo(point(x+side*width*0.74,y-rise+1),
                        point(x+side*width*0.46,y-rise*0.57),point(x+side*width*0.3,y-rise*0.42))
                    stroke(r,renderer,Color.rgb(119,60,44),f.seal*3.2)
                end
                renderer:restore()
                return
            end
        end
        local corners = -lipRise[f.id]*(1-worry-wonder)+(10+0.17*w)*worry+9*wonder
        if tip>0 then
            corners = 6*worry
            w *= 0.88
        end
        local h = worryDepth[f.id]*worry + (if f.id==14 then 13 else 18)*wonder
        y += worry*(if tip>0 then 0 else 2)
        p:reset()
        p:moveTo(point(x-w,y+corners))
        p:cubicTo(point(x-0.72*w,y+corners*0.32),point(x-0.43*w,y),point(x,y))
        p:cubicTo(point(x+0.43*w,y),point(x+0.72*w,y+corners*0.32),point(x+w,y+corners))
        if h > 0.05 then
            local bottom = y+h
            local outer = y+corners+(0.97-0.58*wonder)*h
            p:cubicTo(point(x+w,outer),point(x+w*0.79,bottom+0.16*h*worry),point(x,bottom))
            p:cubicTo(point(x-w*0.79,bottom+0.16*h*worry),point(x-w,outer),point(x-w,y+corners))
            p:close()
            fill(r,renderer,Color.rgb(87,27,48))
            stroke(r,renderer,Color.rgb(66,22,45),f.seal*2.8)
            p:reset()
            p:moveTo(point(x-w*0.68,bottom+h*0.06))
            p:cubicTo(point(x-w*0.46,bottom-h*0.41),point(x+w*0.46,bottom-h*0.41),point(x+w*0.68,bottom+h*0.06))
            p:cubicTo(point(x+w*0.34,bottom),point(x-w*0.34,bottom),point(x-w*0.68,bottom+0.06*h))
            p:close()
            fill(r,renderer,Color.rgb(246,119,130))
            if f.id==1 or f.id==6 or f.id==7 or f.id==9 then
                for index=1,2 do
                    local side = if index==1 then -1 else 1
                    local cx = x+side*w*0.48
                    local cy = y+corners*0.245+0.5
                    local radius = 0.155*w*math.min(1,h/14)
                    p:reset()
                    p:moveTo(point(cx-radius,cy))
                    p:lineTo(point(cx+radius,cy))
                    p:lineTo(point(cx+radius*0.76,cy+radius*1.34))
                    p:cubicTo(point(cx+radius*0.56,cy+radius*2.43),point(cx-radius*0.56,cy+radius*2.43),point(cx-radius*0.76,cy+radius*1.34))
                    p:close()
                    fill(r,renderer,white)
                end
            end
        else
            stroke(r,renderer,Color.rgb(70,28,55),f.seal*4.3)
        end
    end
    renderer:restore()
end

-- These tiny signs occupy the space left by the portrait's lean.
local function cues(r: Rig, renderer: Renderer, f: Face)
    local t = if r.still and r.still.value then 0 else r.elapsed
    local p = r.path
    local think,read,write = r.weights[2],r.weights[3],r.weights[4]
    local k = if r.selected == 0 then 1 else 4
    renderer:save()
    local x,y = if k==1 then f.x else 0, if k==1 then f.y else 0
    renderer:transform(Mat2D.withScaleAndTranslation(k,k,x,y))
    if think > 0.02 then
        renderer:save()
        local phase = 2*math.pi*t/f.profile.period + f.id
        local left = f.id==10 or f.id==8 or f.id==15
        local z = think*(if f.id==6 or f.id==12 then 0.86 else 1)
        renderer:transform(Mat2D.withScaleAndTranslation(if left then -z else z,z,if left then 60 else 326,42+3*math.sin(phase)))
        disk(r,renderer,-41,51,6,blue)
        disk(r,renderer,-41,51,3.3,white)
        disk(r,renderer,-29,37,9,blue)
        disk(r,renderer,-29,37,5.7,white)
        p:reset()
        p:moveTo(point(-26,21))
        p:cubicTo(point(-52,21),point(-51,-13),point(-30,-14))
        p:cubicTo(point(-27,-37),point(8,-40),point(14,-20))
        p:cubicTo(point(43,-25),point(52,16),point(21,20))
        p:cubicTo(point(9,27),point(-11,27),point(-26,21))
        p:close()
        fill(r,renderer,white)
        stroke(r,renderer,blue,4)
        for j=-1,1 do
            disk(r,renderer,j*14,-2-2*math.sin(phase*3-j),4.5,blue)
        end
        renderer:restore()
    end
    if read > 0.02 then
        renderer:save()
        renderer:transform(Mat2D.withScaleAndTranslation(read,read,184,328))
        for index=1,2 do
                    local side = if index==1 then -1 else 1
            p:reset()
            if side == -1 then
                p:moveTo(point(0,-8))
                p:lineTo(point(0,30))
                p:cubicTo(point(-19,21),point(-30,17),point(-49,18))
                p:lineTo(point(-53,-25))
                p:cubicTo(point(-34,-27),point(-17,-20),point(0,-8))
            else
                p:moveTo(point(0,-8))
                p:cubicTo(point(17,-20),point(34,-27),point(53,-25))
                p:lineTo(point(49,18))
                p:cubicTo(point(30,17),point(19,21),point(0,30))
            end
            p:close()
            fill(r,renderer,if side==1 then blue else Color.rgb(80,128,227))
            stroke(r,renderer,Color.rgb(37,58,129),3)
            p:reset()
            p:moveTo(point(0,-4))
            p:cubicTo(point(side*15,-12),point(side*32,-18),point(side*46,-19))
            stroke(r,renderer,paper,6)
        end
        local flip = ease(((t*0.66+f.id*0.19)%1-0.6)/0.40)
        if flip>0 and flip<1 then
            p:reset()
            p:moveTo(point(0,-6))
            p:cubicTo(point(3,-18),point(10-20*flip,-22),point(42-84*flip,-21-16*math.sin(flip*math.pi)))
            p:lineTo(point(41-82*flip,-15))
            p:close()
            fill(r,renderer,paper)
        end
        renderer:restore()
    end
    if write > 0.02 then
        renderer:save()
        renderer:transform(Mat2D.withScaleAndTranslation(write,write,235,342))
        local pen = math.sin(10.4*t+f.id)
        local u = 10+pen*11
        local v = 10+math.sin(13.6*t)*3
        p:reset()
        p:moveTo(point(-61,13))
        p:cubicTo(point(-13,-10),point(-46,26),point(u,v))
        stroke(r,renderer,Color.rgb(115,134,237),5.4)
        renderer:transform(Mat2D.withTranslation(u,v))
        renderer:transform(Mat2D.withRotation(0.63+pen*0.09))
        p:reset()
        p:moveTo(point(0,0))
        p:lineTo(point(-10,-20))
        p:lineTo(point(10,-20))
        p:close()
        fill(r,renderer,Color.rgb(251,198,133))
        p:reset()
        p:moveTo(point(0,-22))
        p:lineTo(point(0,-76))
        stroke(r,renderer,Color.rgb(205,115,30),22)
        stroke(r,renderer,warm,17)
        disk(r,renderer,0,-75,10.7,Color.rgb(246,100,129))
        p:reset()
        p:moveTo(point(-9,-64))
        p:lineTo(point(9,-64))
        stroke(r,renderer,Color.rgb(197,221,255),6)
        disk(r,renderer,0,-1.5,3.7,ink)
        renderer:restore()
    end
    local rays = r.weights[8]
    if rays > 0.02 then
        renderer:save()
        local extent = rays*(0.95+0.05*math.sin(5*t+f.id))
        renderer:transform(Mat2D.withScaleAndTranslation(extent,extent,309,85))
        for j=0,2 do
            local angle = -1.24 + j*0.42
            local u,v = math.cos(angle),math.sin(angle)
            local d = if j == 1 then 54 else 44
            p:reset()
            p:moveTo(point(26*u,26*v))
            p:lineTo(point(d*u,d*v))
            stroke(r,renderer,warm,10)
        end
        renderer:restore()
    end
    local sparkTime = if r.still and r.still.value then 0.46 else r.gestureTime
    local glint = 0.53 + 0.47*beat(sparkTime,0.12,0.46,1.17)
    local spark = r.weights[7]*glint
    if spark > 0.02 then
        for j=0,1 do
            renderer:save()
            local z = spark*(1-j*0.46)
            renderer:transform(Mat2D.withScaleAndTranslation(z,z,326+28*j,51+34*j))
            p:reset()
            p:moveTo(point(0,-26))
            p:cubicTo(point(4,-7),point(7,-4),point(23,0))
            p:cubicTo(point(7,4),point(4,7),point(0,26))
            p:cubicTo(point(-4,7),point(-7,4),point(-23,0))
            p:cubicTo(point(-7,-4),point(-4,-7),point(0,-26))
            p:close()
            fill(r,renderer,warm)
            renderer:restore()
        end
    end
    renderer:restore()
end

local function draw(r: Rig, renderer: Renderer)
    for i,f in r.faces do
        if r.selected==0 or i==r.selected then
            details(r,renderer,f)
            cues(r,renderer,f)
        end
    end
end
return function(): Node<Rig>
    return {
        vm=nil, species=nil, state=nil, still=nil, faces={}, elapsed=0, since=0, gestureTime=0, blockedTime=0,
        active=-1, selected=-1, source={}, weights={1,0,0,0,0,0,0,0,0},
        init=init, advance=advance, draw=draw, path=Path.new(), brush=Paint.with({cap="round",join="round"}),
    }
end
