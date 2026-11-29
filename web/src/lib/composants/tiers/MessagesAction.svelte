<!--
	Messages d'une action sensible sur un tiers (fusion, rupture, anonymisation) : refus du serveur
	traduit sans rien citer de la requête, ré-authentification non faite, réponse illisible. La zone
	reçoit le focus après chaque tentative, pour que le lecteur d'écran lise le résultat.
-->
<script lang="ts">
	import type { VueAction } from '#lib/action-tiers.ts';
	import { messageTiers, type ContexteErreur } from '#lib/tiers.ts';

	interface Props {
		vue: VueAction<unknown>;
		contexte: ContexteErreur;
		/** Phrase d'échec (« La fusion n’a pas été faite. »). */
		echec: string;
		reauthAnnulee: string;
		incertaine: string;
		zone?: HTMLElement;
	}

	let { vue, contexte, echec, reauthAnnulee, incertaine, zone = $bindable() }: Props = $props();
</script>

<div bind:this={zone} tabindex="-1" aria-live="polite">
	{#if vue.erreur}
		<div class="message message-erreur" role="alert">
			<p>{echec} {messageTiers(vue.erreur, contexte)}</p>
		</div>
	{/if}
	{#if vue.reauthAnnulee}
		<div class="message message-avertissement" role="status"><p>{reauthAnnulee}</p></div>
	{/if}
	{#if vue.incertaine}
		<div class="message message-avertissement" role="alert"><p>{incertaine}</p></div>
	{/if}
</div>
