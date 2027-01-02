-- Written by the TPF3 Model Editor.
-- Does what --BEFORE-- does, then moves the pantographs to the height of the
-- overhead wire, and lets sparks fly where they touch it. Each model's own numbers are
-- in transformatorConfig.params:
--   pantograph1Event   the animation that raises it
--   pantograph1Time    how long that is, in milliseconds
--   pantograph1Low     height of its head in the first frame, in metres above the rails
--   pantograph1High    the same in the last frame
--   pantograph1Reach   how many metres its animation goes on past that, for higher wires
--   pantograph1Wire    where its head touches the wire over the game's own track
--   pantograph1Offset  how far in front of the middle of the vehicle it stands
--   pantograph1When    "ALWAYS", or the only way it is raised: "FORWARD" or "BACKWARD"
--   pantograph1Sparks  0 for none, 1 for some, more for more
--   pantograph1Level   on a body that leans: the animation that keeps its head level
--   pantograph1Lift    how many metres further it reaches at the furthest lean
-- and so on up to pantograph4. pantograph1Joints and pantograph1Node are only for the
-- editor: its joints seen from the side, and the part that holds all of it.

local transformator_util = ug_require "::/scripts/transformator_util.tl" as TransformatorUtil
--REQUIRES--

-- It rises and lowers over this many metres where the wire begins or ends.
local FADE : number = 20
-- It stays up where the wire is missing for no more than this many metres.
local GAP : number = 25
-- The wire's height is taken where its head is and this many metres each way.
local AROUND : number = 5
-- The head touches the wire from below: half its thickness lower.
local HALF_WIRE : number = 0.017
-- From the ground to the top of the rails on the game's own track.
local RAILS : number = 0.54
-- Sparks come in bursts of this many milliseconds, and are likelier for a while, then
-- rarer, in turns of so many.
local BURST : number = 90
local SPELL : number = 2500
-- At this speed in metres per second they are as frequent as they get.
local FAST : number = 45
-- There are more of them for so many milliseconds once a head has come up to the wire.
local LANDING : number = 350
-- In full rain the bursts are so many times as frequent, as a wet wire makes poorer
-- contact, and this share of the falling sparks, and of how long they glow, is left.
local WET_BURSTS : number = 2
local WET_SPARKS : number = 0.5
-- Its head is level from this share of the way up, and lies on the roof when folded.
local LEVEL : number = 0.25
-- The game's tilt animation is this long, and upright in the middle.
local TILT_TIME : number = 5000
-- Its tilting script looks at the bend of the track this many metres each way.
local TILT_DISTANCE : number = 80

local function hasWire(api : Transformator.LandVehicleScriptingApi, at : number) : boolean
	local info = api:getVehicleEdgeInfo(at)
	return info ~= nil and info.hasElectricTrack == true
end

-- How many metres from `at` the wire begins or ends that way, if it does within `most`.
local function change(api : Transformator.LandVehicleScriptingApi, at : number, way : number, most : number) : number
	local here = hasWire(api, at)
	if hasWire(api, at + way * most) == here then
		return nil
	end
	local near : number = 0
	local far : number = most
	for __ = 1, 8 do
		local mid = (near + far) / 2
		if hasWire(api, at + way * mid) == here then near = mid else far = mid end
	end
	return far
end

-- The docs don't say whether the game counts the height of the wire from the ground or
-- from the rails. A wire close to the usual height tells. Most are, so what was seen more
-- often holds for all.
local seenGround : number = 0
local seenRails : number = 0

local function aboveRails(api : Transformator.LandVehicleScriptingApi, height : number, usual : number) : number
	local rails : number = RAILS
	local ok, edge = pcall(api.getBaseEdgeInfo, api, 0)
	if ok and edge ~= nil then
		local own = (edge.railBase or 0) + (edge.railHeight or 0)
		if own > 0.2 and own < 1 then
			rails = own
		end
	end
	local asRails = math.abs(height - usual)
	local asGround = math.abs(height - rails - usual)
	if asGround < 0.05 then
		seenGround = seenGround + 1
	elseif asRails < 0.05 then
		seenRails = seenRails + 1
	end
	local ground = asGround < asRails
	if seenGround ~= seenRails then
		ground = seenGround > seenRails
	end
	return ground and height - rails or height
end

-- The height of the wire at one spot as the game gives it, or nil if there is none.
local function heightAt(api : Transformator.LandVehicleScriptingApi, at : number) : number
	local info = api:getVehicleEdgeInfo(at)
	if info == nil or info.hasElectricTrack ~= true then
		return nil
	end
	local height = info.catenaryHeight
	if height == nil or height < 3 or height > 12 then
		height = api:getAverageCatenaryHeight(at + 1, 1 - at)
	end
	if height == nil or height < 3 or height > 12 then
		return nil
	end
	return height
end

-- The height for its head, or nil where there is no wire. The second number goes
-- from 0 to 1 over the first metres of wire.
local function wireHeight(api : Transformator.LandVehicleScriptingApi, at : number, usual : number) : number, number
	local share : number = 1
	local spots : {number} = { at, at, at - AROUND, at + AROUND }
	if hasWire(api, at) then
		for __, way in ipairs({ 1, -1 }) do
			local ends = change(api, at, way, FADE)
			if ends ~= nil and not hasWire(api, at + way * (ends + GAP)) then
				share = math.min(share, ends / FADE)
			end
		end
	else
		local front = change(api, at, 1, GAP)
		local back = change(api, at, -1, GAP)
		if front == nil or back == nil or front + back > GAP then
			return nil, 0
		end
		spots = { at + front + 0.5, at - back - 0.5 }
	end
	local sum : number = 0
	local count : number = 0
	for __, spot in ipairs(spots) do
		local height = heightAt(api, spot)
		if height ~= nil then
			sum = sum + height
			count = count + 1
		end
	end
	if count == 0 then
		return usual, share
	end
	return aboveRails(api, sum / count, usual + HALF_WIRE) - HALF_WIRE, share
end

local function isWanted(when : string, reversed : boolean) : boolean
	if when == "FORWARD" then
		return not reversed
	elseif when == "BACKWARD" then
		return reversed
	end
	return true
end

-- How far the body leans in this frame, from -1 to 1 for the furthest to either side.
-- Worked out as the game's own tilting script does, so the two always agree.
local function leanOf(params : TransformatorParams) : number
	if params.currentInfo.vehicle == nil then
		return 0
	end
	local tilt = transformator_util.calculateTilt(
		params.landVehicleApi,
		params.currentInfo.vehicle.speed,
		TILT_DISTANCE,
		params.currentInfo.landVehicle.reversed
	)
	return math.max(-1, math.min(1, tilt * 2 - 1))
end

-- When the heads that are on their way up to the wire will touch it.
local landings : {string : number} = { }

local function keyOf(params : TransformatorParams, i : integer) : string
	return tostring(params.entityId) .. "/" .. tostring(params.instIndex) .. "/" .. tostring(i)
end

local function movePantographs(params : TransformatorParams, transfsOutput : Transformator.TransfOutput)
	local vehicle = params.currentInfo.landVehicle
	local settings = params.transformatorConfigParams as {string : any}
	if vehicle == nil or settings == nil or params.landVehicleApi == nil then
		return
	end
	local reversed = vehicle.reversed == true
	local lean : number = nil
	for i = 1, 4 do
		local name = "pantograph" .. tostring(i)
		local event = settings[name .. "Event"] as string
		if event ~= nil then
			local time = settings[name .. "Time"] as number
			local low = settings[name .. "Low"] as number
			local high = settings[name .. "High"] as number
			local most = settings[name .. "Wire"] as number
			local offset = settings[name .. "Offset"] as number
			local when = settings[name .. "When"] as string

			local at = reversed and -offset or offset
			local height, share = wireHeight(params.landVehicleApi, at, most)
			local up : number = 0
			if height ~= nil then
				local reach = (settings[name .. "Reach"] as number or 0) / (high - low)
				up = math.max(0, math.min(1 + reach, (height - low) / (high - low))) * share
			end
			local level = settings[name .. "Level"] as string
			if level ~= nil then
				lean = lean or leanOf(params)
				local wanted = isWanted(when, reversed) and up or 0
				local turn = math.min(1, wanted / LEVEL)
				transfsOutput:addAnimationState(level, -1, (1 + lean * turn) * TILT_TIME / 2, false, false)
				local lift = settings[name .. "Lift"] as number
				up = up + lift * lean * lean * turn / (high - low)
			end
			local frame = math.floor(up * time + 0.5)
			local now = isWanted(when, reversed) and frame or 0
			transfsOutput:addAnimationState(event, -1, now, false, false)

			-- Turned round: play the way there instead of jumping.
			local before = params.previousInfo ~= nil and params.previousInfo.landVehicle or nil
			if before ~= nil and (before.reversed == true) ~= reversed then
				local was = isWanted(when, not reversed) and frame or 0
				if was ~= now then
					transfsOutput:triggerAnimation(event, was, now)
					landings[keyOf(params, i)] = now > was and params.currentInfo.world.gameTime + now - was or nil
				end
			end
		end
	end
end

-- Any number gives one from 0 to 1, always the same.
local function chanceOf(n : number) : number
	local x = math.sin(n) * 43758.5453
	return x - math.floor(x)
end

-- The game gives how cloudy it is, and it rains from about nine tenths of the most. The docs
-- have that number end at 0.5 in one place and at 1 in another, so anything well past a half
-- tells which it is.
local mostClouds : number = 0.5

-- How hard it rains, from 0 to 1.
local function rainOf(params : TransformatorParams) : number
	local clouds = params.currentInfo.world.cloudCoverage or 0
	if clouds > 0.55 then
		mostClouds = 1
	end
	return math.max(0, math.min(1, (clouds / mostClouds - 0.88) / 0.08))
end

-- Whether sparks fly from a pantograph in this frame.
local function isSparking(params : TransformatorParams, i : integer, sparks : number, rain : number) : boolean
	local now = params.currentInfo.world.gameTime
	local lands = landings[keyOf(params, i)]
	if lands ~= nil and now >= lands and now < lands + LANDING then
		return true
	end
	local speed = math.abs(params.currentInfo.vehicle.speed)
	if speed < 0.5 then
		return false
	end
	local own = (params.entityId as number) % 1000 + i * 17
	local spell : number = chanceOf(math.floor(now / SPELL) * 1.37 + own) < 0.3 and 3 or 0.4
	local wet = 1 + (WET_BURSTS - 1) * rain
	local chance = sparks * spell * wet * (0.01 + 0.05 * math.min(1, speed / FAST))
	return chanceOf(math.floor(now / BURST) * 0.731 + own * 2.3) < chance
end

local function addSparks(params : TransformatorParams, particleSystem : Transformator.ParticleSystem)
	local settings = params.transformatorConfigParams as {string : any}
	if settings == nil then
		return
	end
	local vehicle = params.currentInfo.vehicle
	local land = params.currentInfo.landVehicle
	local rain = rainOf(params)
	local left = 1 - (1 - WET_SPARKS) * rain
	-- Whether each pantograph sparks, once it has been worked out.
	local known : {integer : boolean} = { }
	for index = 0, particleSystem:getSize() - 1 do
		local id = particleSystem:getParticleId(index)
		local i = math.tointeger(tonumber(id:match("^pantograph(%d)_")))
		if i ~= nil then
			if known[i] == nil then
				local name = "pantograph" .. tostring(i)
				local sparks = settings[name .. "Sparks"] as number or 0
				local on = false
				if sparks > 0 and vehicle ~= nil and land ~= nil and params.landVehicleApi ~= nil then
					local reversed = land.reversed == true
					local offset = settings[name .. "Offset"] as number
					on = isWanted(settings[name .. "When"] as string, reversed)
						and isSparking(params, i, sparks, rain)
						and hasWire(params.landVehicleApi, reversed and -offset or offset)
				end
				known[i] = on
			end
			-- Rain puts out the sparks that fall, not the flash.
			local share : number = id:match("_sparks$") and left or 1
			particleSystem:setFrequencyScale(index, known[i] and share or 0)
			-- The game's script changes these for smoke.
			particleSystem:setSizeScale01(index, 1, 1)
			particleSystem:setLifeTimeScale(index, share)
			particleSystem:setColorOffset(index, api.type.Vec3f.new(0, 0, 0))
			if vehicle ~= nil and vehicle.velocity ~= nil then
				particleSystem:setVelocity(index, vehicle.velocity)
			end
		end
	end
end

local updateFn = function(
	captureParams : NativeLuaTable,
	params : TransformatorParams,
	transfsOutput : Transformator.TransfOutput
)
--CALL--
	movePantographs(params, transfsOutput)
end

local updateParticleSystemFn = function(
	captureParams : NativeLuaTable,
	params : TransformatorParams,
	particleSystem : Transformator.ParticleSystem
)
--PARTICLES--
	addSparks(params, particleSystem)
end

return {
	pantograph = {
		updateFn = updateFn,
		updateParticleSystemFn = updateParticleSystemFn,
--EXPORTS--
	},
}
