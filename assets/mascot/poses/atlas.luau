local names = {"rex", "stegosaurus", "ankylosaurus", "brachiosaurus", "triceratops", "carnotaurus", "velociraptor", "parasaurolophus", "spinosaurus", "dilophosaurus", "pachycephalosaurus", "styracosaurus", "oviraptor", "amargasaurus", "therizinosaurus", "corythosaurus"}
-- Fractional sheet quarters rounded down, with the cut moved to an empty
-- gutter where the artwork extends across a mathematically even partition.
local offsets: {{[string]: number}} = {
    {}, -- rex
    {x12=626, x33=934}, -- stegosaurus
    {y3=942, x12=620, x32=623, x33=935}, -- ankylosaurus
    {}, -- brachiosaurus
    {x33=927}, -- triceratops
    {}, -- carnotaurus
    {x02=626, x12=613, x31=310, x32=616, x33=923}, -- velociraptor
    {x02=626, x12=612, x33=938}, -- parasaurolophus
    {x11=309, x12=603}, -- spinosaurus
    {}, -- dilophosaurus
    {x33=938}, -- pachycephalosaurus
    {x21=311, x31=312, x32=621, x33=921}, -- styracosaurus
    {}, -- oviraptor
    {x12=610}, -- amargasaurus
    {x02=623, y3=941, x32=626, x33=936}, -- therizinosaurus
    {y2=626, x12=619}, -- corythosaurus
}

type Atlas = {
    assets: {Image}, pose: Property<number>?, species: Property<number>?,
    sampler: ImageSampler, clip: Path, background: Paint,
}

local function init(self: Atlas, context: Context): boolean
    local vm = context:viewModel()
    if not vm then return false end
    self.pose = vm:getNumber("pose")
    self.species = vm:getNumber("species")
    local function refresh() context:markNeedsUpdate() end
    if self.pose then self.pose:addListener(refresh) end
    if self.species then self.species:addListener(refresh) end
    for i,name in names do
        self.assets[i] = assert(context:image(name), "Missing model sheet " .. name)
    end
    return true
end

local point = Vector.xy
local function box(p: Path, x: number, y: number, w: number, h: number)
    p:reset()
    p:moveTo(point(x,y))
    p:lineTo(point(x+w,y))
    p:lineTo(point(x+w,y+h))
    p:lineTo(point(x,y+h))
    p:close()
end

local function draw(self: Atlas, renderer: Renderer)
    if not self.species or not self.pose then return end
    local selected = math.clamp(math.round(self.species.value),0,#names)
    local cell = math.clamp(math.round(self.pose.value),0,15)
    local row, col = math.floor(cell/4), cell%4
    local size = if selected == 0 then 384 else 1536
    box(self.clip,0,0,1536,1536)
    renderer:drawPath(self.clip,self.background)
    for i,img in self.assets do
        if selected == 0 or selected == i then
            local cut = offsets[i]
            local x = cut["x"..row..col] or math.floor(313.5*col)
            local y = cut["y"..row] or math.floor(313.5*row)
            local w = (cut["x"..row..(col+1)] or math.floor(313.5*(col+1)))-x
            local h = (cut["y"..(row+1)] or math.floor(313.5*(row+1)))-y
            local s = size/344
            local left = (if selected==0 then ((i-1)%4)*size else 0)+(size-w*s)/2
            local top = (if selected==0 then math.floor((i-1)/4)*size else 0)+(size-h*s)/2
            renderer:save()
            box(self.clip,left,top,w*s,h*s)
            renderer:clipPath(self.clip)
            renderer:transform(Mat2D.withScaleAndTranslation(s,s,left-x*s,top-y*s))
            renderer:drawImage(img,self.sampler,"srcOver",1)
            renderer:restore()
        end
    end
end

return function(): Node<Atlas>
    return {
        assets={}, species=nil, pose=nil, init=init, draw=draw,
        sampler=ImageSampler("clamp","clamp","bilinear"), clip=Path.new(),
        background=Paint.with({color=Color.rgb(247,248,253)}),
    }
end
