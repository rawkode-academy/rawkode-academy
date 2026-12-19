package render

import (
	"net"
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"
)

// Supply bare, separately routed RFC1918 addresses by reviewed change. The
// inventory, login and zero-order preview remain usable before approval.
// Exclude Talos pod (10.244/16) and service (10.96/12) networks.
#PrivateHost: string & net.IPv4 & =~"^(10|172\\.(1[6-9]|2[0-9]|3[01])|192\\.168)\\." &
	!~"\\.(0|255)$" & !~"^10\\.(244|9[6-9]|10[0-9]|11[01])\\."
#ApprovedSources: {
	gateway:  #PrivateHost
	recovery: #PrivateHost & !=gateway
	for _, node in cloud.production.nodes {
		gateway:  !=node.ip
		recovery: !=node.ip
	}
}

for _, site in cloud.deployment {
	#ApprovedSources: site.sources
}
