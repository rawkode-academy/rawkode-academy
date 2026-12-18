package render

cilium: {
	kubeProxyReplacement: true
	k8sServiceHost:       "localhost"
	k8sServicePort:       7445
	ipam: mode: "kubernetes"
	cgroup: {autoMount: enabled: false, hostRoot: "/sys/fs/cgroup"}
	securityContext: capabilities: {
		ciliumAgent:      ["CHOWN", "KILL", "NET_ADMIN", "NET_RAW", "IPC_LOCK", "SYS_ADMIN", "SYS_RESOURCE", "DAC_OVERRIDE", "FOWNER", "SETGID", "SETUID", "NET_BIND_SERVICE"]
		cleanCiliumState: ["NET_ADMIN", "SYS_ADMIN", "SYS_RESOURCE"]
	}
	hubble:     {enabled: true, relay: enabled: true, ui: enabled: true}
	gatewayAPI: {enabled: true, hostNetwork: enabled: true}
	envoy: {
		enabled: true
		securityContext: capabilities: {
			envoy:                 ["NET_ADMIN", "SYS_ADMIN", "NET_BIND_SERVICE"]
			keepCapNetBindService: true
		}
	}
}
