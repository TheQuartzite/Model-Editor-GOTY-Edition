-- Written by the TPF3 Model Editor.
-- Does what --BEFORE-- does, then moves the pantographs to the height of the
-- overhead wire. Each model's own numbers are in transformatorConfig.params:
--   pantograph1Event   the animation that raises it
--   pantograph1Time    how long that is, in milliseconds
--   pantograph1Low     height of its head in the first frame, in metres above the rails
--   pantograph1High    the same in the last frame
--   pantograph1Wire    it never goes higher than this
--   pantograph1Offset  how far in front of the middle of the vehicle it stands
--   pantograph1When    "ALWAYS", or the only way it is raised: "FORWARD" or "BACKWARD"
--   pantograph1Level   on a body that leans: the animation that keeps its head level
--   pantograph1Lift    how many metres further it reaches at the furthest lean
-- and so on up to pantograph4. pantograph1Joints and pantograph1Node are only for the
-- editor: its joints seen from the side, and the part that holds all of it.

local transformator_util = ug_require "::/scripts/transformator_util.tl" as TransformatorUtil
--REQUIRES--

-- It rises and lowers over this many metres where the wire begins or ends.
local FADE : number = 20
-- The wire's height is averaged over this many metres each way.
local AVERAGE : number = 15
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

-- The height for its head, or nil where there is no wire. The second number goes
-- from 0 to 1 over the first metres of wire.
local function wireHeight(api : Transformator.LandVehicleScriptingApi, at : number) : number, number
	if not hasWire(api, at) then
		return nil, 0
	end
	local near : number = FADE
	for __, way in ipairs({ 1, -1 }) do
		if not hasWire(api, at + way * FADE) then
			local on : number = 0
			local off : number = FADE
			for __ = 1, 8 do
				local mid = (on + off) / 2
				if hasWire(api, at + way * mid) then on = mid else off = mid end
			end
			near = math.min(near, on)
		end
	end
	return api:getAverageCatenaryHeight(AVERAGE + at, AVERAGE - at), near / FADE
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
			local height, share = wireHeight(params.landVehicleApi, at)
			local up : number = 0
			if height ~= nil then
				height = math.min(height, most)
				up = math.max(0, math.min(1, (height - low) / (high - low))) * share
			end
			local level = settings[name .. "Level"] as string
			if level ~= nil then
				lean = lean or leanOf(params)
				local wanted = isWanted(when, reversed) and up or 0
				local share = math.min(1, wanted / LEVEL)
				transfsOutput:addAnimationState(level, -1, (1 + lean * share) * TILT_TIME / 2, false, false)
				local lift = settings[name .. "Lift"] as number
				up = up + lift * lean * lean * share / (high - low)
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
				end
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

return {
	pantograph = {
		updateFn = updateFn,
--EXPORTS--
	},
}
