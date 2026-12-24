-- Stand-ins for the parts of TPF1's and TPF2's own scripts that vehicle files use.
-- Written for this editor from what the functions do; nothing here is the games' code.
-- Matrices are 16 numbers, column by column, as in the model files.

local M = {}

-- Helpers of some mods ask where they are and load more files from there.
debug = {
	getinfo = function() return { source = "@res/scripts/x.lua", short_src = "x.lua", currentline = 0 } end,
	traceback = function() return "" end,
}
os = {
	getenv = function() end,
	time = function() return 0 end,
	clock = function() return 0 end,
	date = function() return "" end,
}
function loadfile(path)
	local name = tostring(path):match("res/scripts/(.*)%.lua$")
	if not name then return nil, "not here" end
	return function() return require(name) end
end

-- ----- math extras the games add -----

function math.clamp(x, lo, hi) return math.max(lo, math.min(hi, x)) end
function math.lerp(a, b, s) return a + (b - a) * s end
function math.invLerp(x, a, b) return (x - a) / (b - a) end
function math.map(x, a, b, c, d) return c + (d - c) * (x - a) / (b - a) end
function math.mapClamp(x, a, b, c, d)
	return math.clamp(math.map(x, a, b, c, d), math.min(c, d), math.max(c, d))
end
function math.round(x) return math.floor(x + 0.5) end
function math.sign(x) return x < 0 and -1 or (x > 0 and 1 or 0) end
function math.randf(a, b) return (a + b) / 2 end
math.random = function(a, b)
	-- The same answer every time, so a mod converts the same way twice.
	if not a then return 0.5 end
	if not b then a, b = 1, a end
	return math.floor((a + b) / 2)
end
math.randomseed = function() end
math.pow = math.pow or function(a, b) return a ^ b end

-- ----- vectors -----

local function vector(keys)
	local V, mt = {}, {}
	function V.new(...)
		local given, v = { ... }, {}
		for i, k in ipairs(keys) do v[k] = given[i] end
		return setmetatable(v, mt)
	end
	local function each(f)
		local out = {}
		for i, k in ipairs(keys) do out[i] = f(k) end
		return V.new((table.unpack or unpack)(out))
	end
	function V.add(a, b) return each(function(k) return a[k] + b[k] end) end
	function V.sub(a, b) return each(function(k) return a[k] - b[k] end) end
	function V.mul(f, v)
		if type(v) == "number" then f, v = v, f end
		return each(function(k) return f * v[k] end)
	end
	function V.dot(a, b)
		local s = 0
		for _, k in ipairs(keys) do s = s + a[k] * b[k] end
		return s
	end
	function V.length(v) return math.sqrt(V.dot(v, v)) end
	function V.distance(a, b) return V.length(V.sub(a, b)) end
	function V.normalize(v)
		local n = V.length(v)
		return V.mul(n == 0 and 0 or 1 / n, v)
	end
	function V.angleUnit(a, b) return math.acos(math.clamp(V.dot(a, b), -1, 1)) end
	mt.__add, mt.__sub, mt.__mul = V.add, V.sub, V.mul
	mt.__unm = function(v) return V.mul(-1, v) end
	return V
end

local vec2 = vector { "x", "y" }
local vec3 = vector { "x", "y", "z" }
local vec4 = vector { "x", "y", "z", "w" }
function vec3.cross(a, b)
	return vec3.new(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x)
end
function vec3.xyAngle(v) return math.atan2(v.y, v.x) end
M.vec2, M.vec3, M.vec4 = vec2, vec3, vec4

-- ----- matrices -----

local transf = {}

function transf.new(a, b, c, d)
	return { a.x, a.y, a.z, a.w, b.x, b.y, b.z, b.w, c.x, c.y, c.z, c.w, d.x, d.y, d.z, d.w }
end
function transf.mul(a, b)
	local out = {}
	for col = 0, 3 do
		for row = 1, 4 do
			local s = 0
			for k = 0, 3 do s = s + a[k * 4 + row] * b[col * 4 + k + 1] end
			out[col * 4 + row] = s
		end
	end
	return out
end
function transf.transl(t) return { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, t.x, t.y, t.z, 1 } end
function transf.scale(s) return { s.x, 0, 0, 0, 0, s.y, 0, 0, 0, 0, s.z, 0, 0, 0, 0, 1 } end
function transf.rotX(a)
	local s, c = math.sin(a), math.cos(a)
	return { 1, 0, 0, 0, 0, c, s, 0, 0, -s, c, 0, 0, 0, 0, 1 }
end
function transf.rotY(a)
	local s, c = math.sin(a), math.cos(a)
	return { c, 0, -s, 0, 0, 1, 0, 0, s, 0, c, 0, 0, 0, 0, 1 }
end
function transf.rotZ(a)
	local s, c = math.sin(a), math.cos(a)
	return { c, s, 0, 0, -s, c, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1 }
end
local function at(m, t)
	m[13], m[14], m[15] = t.x, t.y, t.z
	return m
end
function transf.rotZTransl(a, t) return at(transf.rotZ(a), t) end
-- The angles are given in the order z, y, x: `rot.x` turns around z.
function transf.rotZYXTransl(rot, t)
	return at(transf.mul(transf.rotZ(rot.x), transf.mul(transf.rotY(rot.y), transf.rotX(rot.z))), t)
end
function transf.scaleRotZYXTransl(s, rot, t)
	return transf.mul(transf.rotZYXTransl(rot, t), transf.scale(s))
end
function transf.scaleXYZRotZTransl(s, a, t)
	return transf.mul(transf.rotZTransl(a, t), transf.scale(s))
end
function transf.scaleRotZTransl(s, a, t)
	return transf.scaleXYZRotZTransl(vec3.new(s, s, s), a, t)
end
function transf.rotYCntTransl(a, cnt, t)
	local back = vec3.new(-cnt.x, -cnt.y, -cnt.z)
	return transf.mul(transf.transl(vec3.add(cnt, t)), transf.mul(transf.rotY(a), transf.transl(back)))
end
function transf.degToRad(x, y, z) return vec3.new(math.rad(x), math.rad(y), math.rad(z)) end
function transf.flipY(m)
	local out = {}
	for i = 1, 16 do out[i] = (i % 4 == 2) and -m[i] or m[i] end
	return out
end
M.transf = transf

-- ----- sounds -----
-- A sound set works out volume and pitch with a function. The converter calls that
-- function with many speeds and writes down the curves it gives; `__bends` collects
-- where the mod's own curves bend, so none of their corners are lost.

__bends = {}

local audioutil = {}
function audioutil.sampleCurve(nodes, x)
	for _, n in ipairs(nodes) do __bends[n[1]] = true end
	if #nodes == 0 then return 0 end
	if x <= nodes[1][1] then return nodes[1][2] end
	for i = 2, #nodes do
		local a, b = nodes[i - 1], nodes[i]
		if x <= b[1] then
			if b[1] == a[1] then return b[2] end
			return a[2] + (b[2] - a[2]) * (x - a[1]) / (b[1] - a[1])
		end
	end
	return nodes[#nodes][2]
end
function audioutil.plotSqrt(x0, y0, x1, y1, num)
	local out = {}
	for i = 0, num do
		local f = i / num
		out[#out + 1] = { x0 + (x1 - x0) * f * f, y0 + (y1 - y0) * f }
	end
	return out
end
function audioutil.plotSqrtY(ref, y0, y1)
	local x0, x1 = y0 * y0 * ref, y1 * y1 * ref
	local step = x0 < 0.1 and 0.025 or (x0 < 0.2 and 0.05 or 0.1)
	local n, out = math.max(math.round((x1 - x0) / step), 1), {}
	for i = 0, n do
		local x = x0 + (x1 - x0) * i / n
		out[#out + 1] = { x, math.sqrt(x / ref) }
	end
	return out
end
M.audioutil = audioutil

-- These depend on more than speed, and TPF3 has a helper of its own for each, so
-- they only say which one it is.
local effects = { sampleCurve = audioutil.sampleCurve }
function effects.squeal() return { gain = 0, pitch = 1, __kind = "squeal" } end
function effects.brake(_, _, maxGain) return { gain = 0, pitch = 1, __kind = "brake", __a = maxGain } end
function effects.clacks(_, _, _, axleRefWeight)
	return { gain = 1, pitch = 1, __kind = "clacks", __a = axleRefWeight }
end
function effects.chuffs(_, _, fastFreq, _, refWeight)
	local function part(which) return { gain = 1, pitch = 1, __kind = which, __a = fastFreq, __b = refWeight } end
	return { idleTrack = part("chuffIdle"), fastTrack = part("chuffFast"), event = part("chuff") }
end
M.soundeffectsutil = effects

local sets = {}
function sets.makeSoundSet()
	local fns, result = {}, { tracks = {}, events = {} }
	return {
		tracks = {}, events = {}, updateFns = fns, result = result,
		updateFn = function(input)
			for _, f in ipairs(fns) do f(input) end
			return result
		end,
	}
end
local function follow(data, slot, fn)
	data.updateFns[#data.updateFns + 1] = function(input) fn(slot, input) end
end
local function copy(to, from) for k, v in pairs(from) do to[k] = v end end
function sets.addTrack(data, name, refDist, fn)
	local slot = { gain = 1, pitch = 1 }
	data.tracks[#data.tracks + 1] = { name = name, refDist = refDist }
	data.result.tracks[#data.tracks] = slot
	if fn then follow(data, slot, fn) end
end
function sets.addEvent(data, key, names, refDist, fn)
	local slot = { gain = 1, pitch = 1 }
	data.events[key] = { names = names, refDist = refDist }
	data.result.events[key] = slot
	if fn then follow(data, slot, fn) end
end
local function curves(gain, pitch, param)
	return function(slot, input)
		slot.gain = audioutil.sampleCurve(gain, input[param])
		if pitch then slot.pitch = audioutil.sampleCurve(pitch, input[param]) end
	end
end
function sets.addTrackParam01(data, name, refDist, gain, pitch, param)
	sets.addTrack(data, name, refDist, curves(gain, pitch, param))
end
function sets.addSimpleTrackParam01(data, name, refDist, param)
	sets.addTrack(data, name, refDist, curves({ { 0, 0 }, { 1, 1 } }, nil, param))
end
function sets.addTrackDefault(data, name, refDist) sets.addTrack(data, name, refDist) end
function sets.addEventParam01(data, key, names, refDist, gain, pitch, param)
	sets.addEvent(data, key, names, refDist, curves(gain, pitch, param))
end
function sets.addTrackSqueal(data, name, refDist)
	sets.addTrack(data, name, refDist, function(slot) copy(slot, effects.squeal()) end)
end
function sets.addTrackBrake(data, name, refDist, maxGain)
	sets.addTrack(data, name, refDist, function(slot) copy(slot, effects.brake(nil, nil, maxGain)) end)
end
function sets.addEventClacks(data, names, refDist, axleRefWeight)
	sets.addEvent(data, "clacks", names, refDist, function(slot)
		copy(slot, effects.clacks(nil, nil, nil, axleRefWeight))
	end)
end
function sets.makeSteamTrain(data, idle, fast, dist, chuffs, chuffDist, fastFreq, refWeight)
	local parts = effects.chuffs(nil, nil, fastFreq, nil, refWeight)
	sets.addTrack(data, idle, dist, function(slot) copy(slot, parts.idleTrack) end)
	sets.addTrack(data, fast, dist, function(slot) copy(slot, parts.fastTrack) end)
	sets.addEvent(data, "chuffs", chuffs, chuffDist, function(slot) copy(slot, parts.event) end)
end
function sets.makeRoadVehicle2(data, speeds, idle, idleSpeed, idleGain0, drive, driveSpeed, dist, param)
	sets.addTrackParam01(data, idle, dist,
		{ { 0, idleGain0 }, { speeds[1], 1 }, { speeds[2], 1 }, { speeds[3], 0 } },
		audioutil.plotSqrtY(idleSpeed, 0.8, 1.25), param)
	sets.addTrackParam01(data, drive, dist, { { speeds[2], 0 }, { speeds[3], 1 } },
		audioutil.plotSqrtY(driveSpeed, 0.8, 1.5), param)
end
M.soundsetutil = sets

return M
