-- Define the protocol
local razer_usb = Proto("razer_usb", "Razer USB Protocol")

-- Define the fields
local f = razer_usb.fields
f.start_byte = ProtoField.uint8("razer_usb.start", "Start Byte", base.HEX, { [0x00] = "PC -> Device", [0x02] = "Device -> PC" })
f.id_byte    = ProtoField.uint8("razer_usb.id", "ID Byte", base.HEX)
f.reserved1  = ProtoField.bytes("razer_usb.res1", "Reserved (3 Bytes)")
f.num_params = ProtoField.uint8("razer_usb.num_params", "Number of Parameters", base.DEC)
f.reserved2  = ProtoField.uint8("razer_usb.res2", "Reserved (1 Byte)", base.HEX)
f.cmd        = ProtoField.uint8("razer_usb.cmd", "Command Byte", base.HEX)
f.sub_cmd    = ProtoField.uint8("razer_usb.sub_cmd", "Sub Command Byte", base.HEX)
f.params     = ProtoField.bytes("razer_usb.params", "Parameters", base.COLON)
f.checksum   = ProtoField.uint8("razer_usb.checksum", "Checksum", base.HEX)
f.status     = ProtoField.string("razer_usb.status", "Checksum Status")

-- Dissector function
function razer_usb.dissector(buffer, pinfo, tree)
    local len = buffer:len()
    -- Razer packets are typically 90 bytes. We check for minimum header size (9 bytes)
    if len ~= 126 and len ~= 118 then return end

    local offset = 36
    if len == 118 then
        offset = 28
    end

    local data = buffer(offset, 90)
    pinfo.cols.protocol = "RAZER"

    -- Create Protocol Tree
    local subtree = tree:add(razer_usb, buffer(offset, 90), "Razer USB Protocol Data")
    
    local start_val = buffer(offset, 1)
    local cmd = buffer(offset + 7, 1)
    local sub_cmd = buffer(offset + 8, 1)

    -- Parse Header Fields
    subtree:add(f.start_byte, start_val)
    subtree:add(f.id_byte,    buffer(offset + 1, 1))
    subtree:add(f.reserved1,  buffer(offset + 2, 3))
    subtree:add(f.num_params, buffer(offset + 5, 1))
    subtree:add(f.reserved2,  buffer(offset + 6, 1))
    subtree:add(f.cmd,        cmd)
    subtree:add(f.sub_cmd,    sub_cmd)

    local num_params = buffer(offset + 9, 1):uint()
    if num_params > 1 and num_params <= 80 then
        subtree:add(f.params, buffer(offset + 9, num_params - 1))
    end

    -- Update Info Column
    local direction = (start_val:uint() == 0x00) and "OUT" or "IN"
    pinfo.cols.info = string.format("[%s] Cmd: 0x%02X, Sub: 0x%02X", 
                                   direction, cmd:uint(), sub_cmd:uint())                              
end

-- Registration
register_postdissector(razer_usb)
